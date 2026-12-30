//! The constructors of the types that may gain fields, used from another crate.

use scarlet_ui_core::accessibility::{
    AccessibilityId, AccessibilityNode, AccessibilityRange, AccessibilityScroll, AccessibilityText,
};
use scarlet_ui_core::element::{TextInputElementState, WindowSizeLimits};
use scarlet_ui_core::event::{KeyModifiers, TouchChange, TouchFrame, TouchPhase};
use scarlet_ui_core::platform::SurfaceRegion;
use scarlet_ui_core::prelude::*;
use scarlet_ui_core::{
    AccessibilityAction, AccessibilityActionRequest, AccessibilityProperties, AccessibilityTree,
    RenderFailure, RenderFailureKind,
};

#[test]
fn modifiers_combine() {
    let flags = |keys: KeyModifiers| [keys.shift, keys.control, keys.alt, keys.super_key];
    let single = [
        KeyModifiers::SHIFT,
        KeyModifiers::CONTROL,
        KeyModifiers::ALT,
        KeyModifiers::SUPER,
    ];
    for (index, keys) in single.into_iter().enumerate() {
        assert_eq!(flags(keys), std::array::from_fn(|flag| flag == index));
        assert_eq!(keys | KeyModifiers::empty(), keys);
    }
    let all = single.into_iter().fold(KeyModifiers::empty(), |a, b| a | b);
    assert_eq!(all, KeyModifiers::from_flags(true, true, true, true));

    let primary = KeyModifiers::empty().with_primary();
    assert!(primary.primary());
    let expected = if cfg!(target_os = "macos") {
        KeyModifiers::SUPER
    } else {
        KeyModifiers::CONTROL
    };
    assert_eq!(primary, expected);
}

#[test]
fn window_limits_say_whether_the_window_can_be_resized() {
    let size = Size::new(300.0, 200.0);
    let fixed = WindowSizeLimits::fixed(size);
    assert_eq!((fixed.min, fixed.max), (Some(size), Some(size)));
    assert!(!fixed.resizable);
    let between = WindowSizeLimits::between(Some(size), None);
    assert_eq!((between.min, between.max), (Some(size), None));
    assert!(between.resizable);
}

#[test]
fn input_has_all_that_was_given() {
    let change = TouchChange::new(1, 2, 3, 4, TouchPhase::Move, 5.0, 6.0, Some(7), Some(8));
    assert_eq!((change.seat_id, change.serial, change.time_ns), (1, 2, 3));
    assert_eq!((change.id, change.phase), (4, TouchPhase::Move));
    assert_eq!((change.x, change.y), (5.0, 6.0));
    assert_eq!((change.pressure, change.touch_major), (Some(7), Some(8)));
    let frame = TouchFrame::new(1, 2, 3, vec![change]);
    assert_eq!((frame.seat_id, frame.serial, frame.time_ns), (1, 2, 3));
    assert_eq!(frame.changes, [change]);

    let pad = GamepadEvent::new(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, true);
    assert_eq!((pad.device_id, pad.time_ns, pad.buttons), (1, 2, 3));
    assert_eq!((pad.left_x, pad.left_y), (4, 5));
    assert_eq!((pad.right_x, pad.right_y), (6, 7));
    assert_eq!((pad.left_trigger, pad.right_trigger), (8, 9));
    assert_eq!((pad.hat_x, pad.hat_y, pad.reset), (10, 11, true));

    let bounds = Rect::from_xywh(1.0, 2.0, 30.0, 40.0);
    let editor = TextInputElementState::new(bounds);
    assert_eq!(editor.input_rect, bounds);
    assert_eq!(editor.cursor_rect, Rect::new(bounds.origin, Size::ZERO));
    assert!(editor.surrounding_text.is_empty() && editor.automatic_software_keyboard);

    let region = SurfaceRegion::new(bounds, 5.0);
    assert_eq!((region.rect, region.corner_radius), (bounds, 5.0));
    assert!(region.accepts_input && region.blur_radius == 0.0);
    let region = region.blur_radius(3.0).accepts_input(false);
    assert!(!region.accepts_input && region.blur_radius == 3.0);
}

#[test]
fn text_types_have_all_that_was_given() {
    let span = TextStyleSpan::new(1..3, Color::RED);
    assert_eq!((span.range.clone(), span.color()), (1..3, Some(Color::RED)));
    let line = TextDiagnosticSpan::new(1..3, Color::RED);
    assert_eq!((line.range, line.color), (1..3, Color::RED));
    let hint = TextInlayHint::new(4, ": u8", Color::BLUE);
    assert_eq!(
        (hint.byte, hint.label.as_str(), hint.color),
        (4, ": u8", Color::BLUE)
    );

    // The caret may be before the anchor.
    let back = TextSelection::new(TextPosition::new(7), TextPosition::new(2));
    assert_eq!((back.anchor.byte, back.caret.byte), (7, 2));
    let forth = TextSelection::range(2..7);
    assert_eq!((forth.anchor.byte, forth.caret.byte), (2, 7));

    let cell = TextGridCell::new('a', Color::BLACK, Color::WHITE)
        .foreground(Color::RED)
        .background(Color::BLUE)
        .bold(true)
        .faint(true)
        .italic(true)
        .underline(true)
        .underline_color(Some(Color::GREEN))
        .underline_thickness(2)
        .inverse(true)
        .strikethrough(true);
    assert_eq!(
        (cell.foreground, cell.background),
        (Color::RED, Color::BLUE)
    );
    assert!(cell.bold && cell.faint && cell.italic && cell.underline);
    assert!(cell.inverse && cell.strikethrough);
    assert_eq!(cell.underline_color, Some(Color::GREEN));
    assert_eq!(cell.underline_thickness, 2);
    assert!(!TextGridCursor::new(1, 2).visible(false).visible);

    let variant = FontVariant::new();
    assert_eq!(variant, FontVariant::default());
    let variant = variant.weight(FontWeight::Bold).monospaced();
    assert!(!variant.monospaced_digits && variant.monospaced_digits().monospaced_digits);
    assert!(variant.monospaced && !variant.italic && variant.weight == FontWeight::Bold);
}

#[test]
fn tab_colors_are_set_one_by_one() {
    let color = |value| Color::rgb(value, 0, 0);
    let style = TabStyle::default()
        .background(color(1))
        .selected(color(2))
        .hover(color(3))
        .border(color(4))
        .text(color(5))
        .selected_text(color(6))
        .indicator(color(7), 2.5);
    assert_eq!(style.background_color, color(1));
    assert_eq!(style.selected_color, color(2));
    assert_eq!(style.hover_color, color(3));
    assert_eq!(style.border_color, color(4));
    assert_eq!(style.text_color, color(5));
    assert_eq!(style.selected_text_color, color(6));
    assert_eq!(style.indicator_color, color(7));
    assert_eq!(style.indicator_height, 2.5);
}

#[test]
fn accessibility_types_have_all_that_was_given() {
    let range = AccessibilityRange::new(1.0, 0.0, 4.0, 0.5);
    assert_eq!(
        (range.value, range.min, range.max, range.step),
        (1.0, 0.0, 4.0, 0.5)
    );
    let scroll = AccessibilityScroll::new(Point::new(1.0, 2.0), Point::new(3.0, 4.0));
    assert_eq!(scroll.offset, Point::new(1.0, 2.0));
    assert_eq!(scroll.max, Point::new(3.0, 4.0));
    let text = AccessibilityText::new(TextDocument::from_str("abc"), TextSelection::range(0..1));
    assert_eq!(text.document.as_str(), "abc");
    assert_eq!(text.selection, TextSelection::range(0..1));

    let window = AccessibilityId::WINDOW;
    let node = AccessibilityNode::new(
        window,
        Rect::from_xywh(0.0, 0.0, 1.0, 1.0),
        AccessibilityProperties::new(AccessibilityRole::default()).label("Main"),
        Vec::new(),
    );
    let tree = AccessibilityTree::new(vec![node.clone()], window);
    assert_eq!((tree.node(window), tree.focus), (Some(&node), window));
    let request = AccessibilityActionRequest::new(window, AccessibilityAction::Focus);
    assert_eq!(
        (request.target, request.action),
        (window, AccessibilityAction::Focus)
    );

    let failure = RenderFailure::new(RenderFailureKind::Busy, "later");
    assert_eq!(failure.kind, RenderFailureKind::Busy);
    assert_eq!(failure.reason, "later");
}
