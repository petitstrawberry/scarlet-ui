use super::*;
use crate::accessibility::{AccessibilityNode, AccessibilityRole};
use crate::event::Event;
use crate::pipeline::RenderingPipeline;
use crate::renderer::PresentedFrame;
use crate::state::generate_state_id;
use crate::view::ViewExt;
use crate::views::rebuilt::Rebuilt;
use crate::views::{NumberField, SearchField, StepValue, TextView, VStack, Window};
use alloc::vec::Vec;
use core::cell::RefCell;

fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

struct Host(RenderingPipeline);

impl Host {
    /// The view in a window, 200 wide, with the focus in it.
    fn new(content: impl View + Clone) -> Self {
        let mut pipeline = RenderingPipeline::new();
        let content = VStack::new((
            content.frame_width(200.0),
            TextField::new(state(String::new())).placeholder("Other"),
        ));
        let window = Window::new("Test", content.padding(20.0)).decorated(false);
        pipeline.set_root(window.size(Size::new(300.0, 200.0)).create_element());
        pipeline.layout_initial();
        let mut host = Self(pipeline);
        host.frame();
        host.key(KeyCode::Tab, KeyModifiers::empty());
        host
    }

    fn frame(&mut self) {
        self.0.render_for_present().unwrap();
    }

    fn send(&mut self, event: Event) -> bool {
        let handled = self.0.handle_event(&event);
        self.frame();
        handled
    }

    fn key(&mut self, keycode: KeyCode, modifiers: KeyModifiers) -> bool {
        self.send(Event::Keyboard(KeyEvent::Released { keycode, modifiers }));
        self.send(Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }))
    }

    fn write(&mut self, text: &str) {
        for c in text.chars() {
            self.send(Event::Keyboard(KeyEvent::Char { c }));
        }
    }

    fn click(&mut self, x: i32, y: i32) {
        let button = MouseButton::Left;
        self.send(Event::Mouse(MouseEvent::ButtonPressed {
            button,
            x,
            y,
            click_count: 1,
        }));
        self.send(Event::Mouse(MouseEvent::ButtonReleased {
            button,
            x,
            y,
            click_count: 1,
        }));
    }

    fn nodes(&self) -> Vec<AccessibilityNode> {
        self.0.accessibility_tree().nodes
    }

    fn shown(&self) -> String {
        let nodes = self.nodes();
        let text = nodes.iter().find_map(|node| node.properties.text.as_ref());
        text.unwrap().document.as_str().into_owned()
    }

    /// In the field.
    fn caret(&self) -> Rect {
        let mut caret = self.0.focused_text_input_state().unwrap().cursor_rect;
        caret.origin.x -= 20.0;
        caret
    }
}

fn word() -> KeyModifiers {
    KeyModifiers {
        control: !cfg!(target_os = "macos"),
        alt: cfg!(target_os = "macos"),
        ..KeyModifiers::empty()
    }
}

fn primary() -> KeyModifiers {
    KeyModifiers {
        control: !cfg!(target_os = "macos"),
        super_key: cfg!(target_os = "macos"),
        ..KeyModifiers::empty()
    }
}

const PLAIN: KeyModifiers = KeyModifiers::empty();

#[test]
fn a_long_text_moves_with_the_caret() {
    let text = state(String::new());
    let mut host = Host::new(TextField::new(text.clone()));
    let start = host.caret().left();
    for _ in 0..12 {
        host.write("many words ");
        let caret = host.caret();
        assert!(caret.left() >= start && caret.right() <= 200.0, "{caret:?}");
    }
    assert!(host.caret().right() > 180.0, "at the end");
    let end = host.caret();
    host.key(KeyCode::Left, PLAIN);
    assert!(host.caret().left() < end.left(), "the text stays");
    host.key(KeyCode::Right, PLAIN);
    assert_eq!(host.caret(), end);
    host.key(KeyCode::Home, PLAIN);
    assert_eq!(host.caret().left(), start);
    host.key(KeyCode::End, PLAIN);
    // No room is left free behind the text.
    for _ in 0..8 {
        host.key(KeyCode::Backspace, word());
        assert!(host.caret().right() > 180.0);
    }
    // A click goes to what is seen there.
    host.click(30, 34);
    host.write("|");
    let written = text.get();
    assert!(written.find('|').unwrap() > 10, "{written}");
    text.set(String::from("short"));
    host.frame();
    host.key(KeyCode::End, PLAIN);
    host.key(KeyCode::Home, PLAIN);
    assert_eq!(host.caret().left(), start);
}

#[test]
fn keys_move_and_delete_by_word() {
    let text = state(String::from("one two 東京タワー"));
    let mut host = Host::new(TextField::new(text.clone()));
    host.key(KeyCode::Backspace, word());
    assert_eq!(text.get(), "one two 東京");
    host.key(KeyCode::Left, word());
    host.key(KeyCode::Left, word());
    host.write("&");
    assert_eq!(text.get(), "one &two 東京");
    host.key(KeyCode::Delete, word());
    assert_eq!(text.get(), "one & 東京");
    // A secret does not tell where its words are.
    let secret = state(String::from("one two"));
    let mut host = Host::new(TextField::new(secret.clone()).secure(true));
    host.key(KeyCode::Backspace, word());
    assert_eq!(secret.get(), "");
    assert!(!host.key(KeyCode::Char('z'), primary()));
}

fn edits_are_taken_back(text: &State<String>, view: impl View + Clone) {
    let mut host = Host::new(view);
    let redo = KeyModifiers {
        shift: true,
        ..primary()
    };
    let z = KeyCode::Char('z');
    assert!(!host.key(z, primary()), "for the application");
    host.key(KeyCode::End, PLAIN);
    host.write("one two");
    host.key(KeyCode::Backspace, PLAIN);
    host.key(KeyCode::Backspace, PLAIN);
    assert_eq!(text.get(), "one t");
    for expected in ["one two", "one ", ""] {
        assert!(host.key(z, primary()));
        assert_eq!(text.get(), expected);
    }
    assert!(!host.key(z, primary()));
    for expected in ["one ", "one two", "one t"] {
        assert!(host.key(z, redo));
        assert_eq!(text.get(), expected);
    }
    host.key(z, primary());
    host.write("s");
    assert_eq!(text.get(), "one twos");
    assert!(!host.key(z, redo), "another way was taken");
    // What was set by the application is where it starts from.
    text.set(String::from("new"));
    host.frame();
    assert!(!host.key(z, primary()));
    assert_eq!(text.get(), "new");
}

#[test]
fn edits_of_a_field_are_taken_back() {
    let text = state(String::new());
    edits_are_taken_back(&text, TextField::new(text.clone()));
}

#[test]
fn edits_of_a_text_view_are_taken_back() {
    let text = state(String::new());
    let selection = state(TextSelection::collapsed(0));
    let copy = Rc::new(RefCell::new(TextDocument::new()));
    let mirror = copy.clone();
    let view = TextView::new(text.clone(), selection.clone()).on_text_change(move |delta| {
        let range = delta.replaced_range.clone();
        let edited = mirror.borrow().replace(range, &delta.inserted).0;
        *mirror.borrow_mut() = edited;
    });
    // Those who follow the edits see these as well.
    let mut host = Host::new(view.clone().frame_height(80.0));
    host.write("ab c");
    host.key(KeyCode::Char('z'), primary());
    assert_eq!(text.get(), "ab ");
    assert_eq!(copy.borrow().as_str(), "ab ");
    assert_eq!(selection.get(), TextSelection::collapsed(3));
    text.set(String::new());
    edits_are_taken_back(&text, view.clone().frame_height(80.0));
    text.set(String::new());
    let mut host = Host::new(view.undo(false).frame_height(80.0));
    host.write("ab");
    assert!(!host.key(KeyCode::Char('z'), primary()));
}

#[test]
fn a_search_field_can_be_cleared() {
    let text = state(String::new());
    let query = text.clone();
    let view = SearchField::new(query).placeholder("Songs");
    let mut host = Host::new(view);
    let button = |host: &Host| {
        let nodes = host.nodes();
        let node = nodes
            .iter()
            .find(|node| node.properties.role == AccessibilityRole::Button);
        node.map(|node| node.bounds)
    };
    assert_eq!(button(&host), None);
    let empty = host.caret();
    host.write("long enough to reach the button at the end");
    let place = button(&host).unwrap();
    let field = host.nodes().iter().find_map(|node| {
        (node.properties.role == AccessibilityRole::SearchField).then_some(node.bounds)
    });
    let caret = host.caret().right() + field.unwrap().left();
    assert!(caret <= place.left(), "{caret} {place:?}");
    let center = place.center();
    host.click(center.x as i32, center.y as i32);
    assert_eq!(text.get(), "");
    assert_eq!(host.caret(), empty, "and the focus stays");
    host.write("again");
    host.key(KeyCode::Escape, PLAIN);
    assert_eq!(text.get(), "");
    host.write("x");
    assert_eq!(text.get(), "x");
}

#[test]
fn a_number_field_keeps_to_numbers() {
    let value = state(5.0_f32);
    let changes = Rc::new(RefCell::new(Vec::new()));
    let (log, bound) = (changes.clone(), value.clone());
    let view = Rebuilt::new(value.clone(), move |_| {
        let log = log.clone();
        NumberField::new(bound.clone())
            .range(1.0..=50.0)
            .step(0.1)
            .on_change(move |value| log.borrow_mut().push(value))
    });
    let mut host = Host::new(view);
    assert_eq!(host.shown(), "5.0");
    let clear = |host: &mut Host| {
        host.key(KeyCode::Char('a'), primary());
        host.key(KeyCode::Backspace, PLAIN);
    };
    clear(&mut host);
    assert_eq!((host.shown().as_str(), value.get()), ("", 5.0));
    // What is on the way to a number stays as it was written.
    host.write("２.");
    assert_eq!((host.shown().as_str(), value.get()), ("２.", 2.0));
    host.write("25");
    assert_eq!(value.get(), 2.25);
    host.key(KeyCode::Enter, PLAIN);
    assert_eq!(host.shown(), "2.25");
    host.key(KeyCode::Up, PLAIN);
    assert_eq!(host.shown(), "2.3");
    for _ in 0..7 {
        host.key(KeyCode::Up, PLAIN);
    }
    assert_eq!(host.shown(), "3.0");
    clear(&mut host);
    host.write("700");
    assert_eq!(value.get(), 7.0, "not yet beyond the range");
    host.key(KeyCode::Tab, PLAIN);
    assert_eq!((host.shown().as_str(), value.get()), ("50.0", 50.0));
    let shift = KeyModifiers {
        shift: true,
        ..PLAIN
    };
    host.key(KeyCode::Tab, shift);
    clear(&mut host);
    host.write("nan");
    host.key(KeyCode::Tab, PLAIN);
    assert_eq!((host.shown().as_str(), value.get()), ("50.0", 50.0));
    assert_eq!(changes.borrow().last(), Some(&50.0));
    value.set(12.5);
    host.frame();
    assert_eq!(host.shown(), "12.5");

    let count = state(3_u8);
    let mut host = Host::new(NumberField::new(count.clone()).range(0..=99));
    host.write("0");
    assert_eq!(count.get(), 30);
    host.write("0");
    assert_eq!(count.get(), 30);
    host.key(KeyCode::Down, PLAIN);
    assert_eq!(
        (host.shown().as_str(), count.get()),
        ("29", 29),
        "too large for its type"
    );
}

#[test]
fn a_number_that_is_not_edited_stays_as_it_is() {
    let shift = KeyModifiers {
        shift: true,
        ..PLAIN
    };
    let check = |field: fn(NumberField<f64>) -> NumberField<f64>, number: f64, text: &str| {
        let (value, changes) = (state(number), Rc::new(RefCell::new(0)));
        let count = changes.clone();
        let view = field(NumberField::new(value.clone()));
        let mut host = Host::new(view.on_change(move |_| *count.borrow_mut() += 1));
        assert_eq!(host.shown(), text);
        host.key(KeyCode::Enter, PLAIN);
        host.key(KeyCode::Tab, PLAIN);
        host.key(KeyCode::Tab, shift);
        assert_eq!(host.shown(), text);
        assert_eq!((value.get(), *changes.borrow()), (number, 0));
        (host, value)
    };
    check(|field| field, 300_000.25, "300000.25");
    check(|field| field, 4_000_000_000.5, "4000000000.5");
    check(|field| field.step(0.1), 0.1 + 0.2, "0.3");
    // Close to 0 far from where the steps begin.
    let far = 0.1_f64.stepped(0.1, Some(-100.0), true);
    check(|field| field.step(0.1).range(-100.0..=100.0), far, "0.2");
    let (mut host, value) = check(|field| field.decimals(2).step(0.5), 1.2345, "1.23");
    host.key(KeyCode::Up, PLAIN);
    assert_eq!(value.get(), 1.5);
    host.write("9");
    host.key(KeyCode::Tab, PLAIN);
    assert_eq!((host.shown().as_str(), value.get()), ("1.51", 1.51));
}

#[test]
fn enter_shows_the_number_that_was_taken() {
    let screen = |host: &mut Host| {
        let PresentedFrame::Cpu { buffer, .. } = host.0.render_for_present().unwrap() else {
            return None;
        };
        let pixels = (0..200).flat_map(|y| (0..300).map(move |x| (x, y)));
        let pixels = pixels.map(|(x, y)| buffer.get_pixel(x, y).unwrap());
        Some(pixels.collect::<Vec<_>>())
    };
    let value = state(7);
    let mut host = Host::new(NumberField::new(value.clone()).range(0..=50));
    for (text, taken) in [("abc", 7), ("00", 50)] {
        host.write(text);
        host.0.request_redraw();
        let before = screen(&mut host).unwrap();
        let enter = KeyEvent::Pressed {
            keycode: KeyCode::Enter,
            modifiers: PLAIN,
        };
        let handled = host.0.handle_event(&Event::Keyboard(enter));
        assert!(!handled, "it is for what is around the field");
        let after = screen(&mut host).expect("a new frame");
        assert!(after != before);
        host.0.request_redraw();
        assert!(screen(&mut host).unwrap() == after);
        assert_eq!(value.get(), taken);
        host.key(KeyCode::Up, PLAIN);
        host.key(KeyCode::Down, PLAIN);
    }
}
