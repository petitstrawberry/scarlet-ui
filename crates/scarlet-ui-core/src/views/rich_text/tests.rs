use super::*;
use crate::accessibility::{
    AccessibilityAction, AccessibilityActionRequest, AccessibilityNode, AccessibilityTree,
};
use crate::event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent};
use crate::pipeline::RenderingPipeline;
use crate::renderer::PresentedFrame;
use crate::state::{State, generate_state_id};
use crate::view::ViewExt;
use crate::views::{Text, TextRenderObject, VStack, Window};
use core::cell::RefCell;

const WIDTH: usize = 260;
const HEIGHT: usize = 200;

/// Pieces as `text`, with `b`, `i`, `s`, `c` for their looks and the address.
fn pieces(source: &str) -> Vec<(String, String)> {
    markdown::parse(source, &Default::default())
        .into_iter()
        .map(|span| {
            let mut look = String::new();
            for (is_set, mark) in [
                (span.weight == Some(FontWeight::Bold), 'b'),
                (span.italic, 'i'),
                (span.strikethrough, 's'),
                (span.code, 'c'),
            ] {
                if is_set {
                    look.push(mark);
                }
            }
            if let Some(link) = span.link {
                look.push('>');
                look.push_str(&link);
            }
            (span.text, look)
        })
        .collect()
}

#[track_caller]
fn check(source: &str, expected: &[(&str, &str)]) {
    let actual = pieces(source);
    let actual: Vec<_> = actual
        .iter()
        .map(|(text, look)| (text.as_str(), look.as_str()))
        .collect();
    assert_eq!(actual, expected, "{source}");
}

#[test]
fn markdown_marks_the_text_it_surrounds() {
    check("plain", &[("plain", "")]);
    check(
        "a **bold** and *slanted* ~~old~~ `x = 1`",
        &[
            ("a ", ""),
            ("bold", "b"),
            (" and ", ""),
            ("slanted", "i"),
            (" ", ""),
            ("old", "s"),
            (" ", ""),
            ("x = 1", "c"),
        ],
    );
    check("***both***", &[("both", "bi")]);
    check("**a *b* c**", &[("a ", "b"), ("b", "bi"), (" c", "b")]);
    check("__a__ _b_", &[("a", "b"), (" ", ""), ("b", "i")]);
    check("**重要**です", &[("重要", "b"), ("です", "")]);
    check("one\ntwo", &[("one\ntwo", "")]);
}

#[test]
fn markdown_keeps_markers_without_a_partner() {
    for text in [
        "2 * 3 * 4",
        "a ** b",
        "**open",
        "snake_case_name",
        "~one~",
        "`open",
        "[text]",
        "[text] (a)",
        "[text](a",
        "a < b",
        "<tag>",
        "back\\slash",
        "``a`",
    ] {
        check(text, &[(text, "")]);
    }
    check("**a*", &[("*", ""), ("a", "i")]);
    check("\\*a\\* \\[b](c)", &[("*a* [b](c)", "")]);
    check("`**a** \\`", &[("**a** \\", "c")]);
    check("`` a`b ``", &[("a`b", "c")]);
}

#[test]
fn markdown_reads_links() {
    check(
        "see [the *guide*](https://e.com/a_(b) \"Title\").",
        &[
            ("see ", ""),
            ("the ", ">https://e.com/a_(b)"),
            ("guide", "i>https://e.com/a_(b)"),
            (".", ""),
        ],
    );
    check(
        "<https://e.com/x_y_z> <mailto:a@e.com>",
        &[
            ("https://e.com/x_y_z", ">https://e.com/x_y_z"),
            (" ", ""),
            ("a@e.com", ">mailto:a@e.com"),
        ],
    );
    check("[a [b](c)](d)", &[("[a ", ""), ("b", ">c"), ("](d)", "")]);
    check("**[a](b) c**", &[("a", "b>b"), (" c", "b")]);
}

#[test]
fn markdown_takes_time_proportional_to_hostile_text() {
    let start = std::time::Instant::now();
    for pattern in [
        "*a ",
        "**a",
        "a**",
        "_a ",
        "`a",
        "``a`",
        "[",
        "[a](",
        "](",
        "<https://",
        "*_~~",
        "\\",
        "[a](b",
    ] {
        let text = pattern.repeat(8_000);
        let spans = markdown::parse(&text, &Default::default());
        assert!(spans.iter().map(|span| span.text.len()).sum::<usize>() <= text.len());
    }
    // Openers of one marker, then what could close another one.
    let hard = "_a ".repeat(20_000) + &"a* ".repeat(20_000);
    markdown::parse(&hard, &Default::default());
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

#[test]
fn long_text_is_not_looked_up_as_a_name() {
    let mut addresses = markdown::Addresses::new();
    for count in [999, 1001] {
        addresses.insert("\u{e9}".repeat(count), "b".into());
    }
    let is_link = |source: &str| {
        let spans = markdown::parse(source, &addresses);
        spans.iter().any(|span| span.link_address().is_some())
    };
    for (count, expected) in [(999, true), (1001, false)] {
        let name = "\u{e9}".repeat(count);
        assert_eq!(is_link(&format!("[{name}]")), expected);
        assert_eq!(is_link(&format!("[{name}][]")), expected);
    }
    // Each bracket that closes has a longer text before it.
    let start = std::time::Instant::now();
    for close in ["]", "][]"] {
        markdown::parse(&("[".repeat(50_000) + &close.repeat(50_000)), &addresses);
    }
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

fn laid_out(text: &RichText, width: f32) -> Layout {
    let mut layout = Layout::default();
    // The first use of a character may load a font.
    layout.fit(text, width);
    layout.fit(text, width);
    layout
}

fn shown(layout: &Layout) -> Vec<String> {
    layout
        .lines()
        .iter()
        .map(|line| line.fragments.iter().map(|f| f.text.as_str()).collect())
        .collect()
}

const PANGRAM: &str = "The quick brown fox jumps over the lazy dog";

#[test]
fn a_plain_rich_text_is_laid_out_like_a_text() {
    for (width, content) in [
        (f32::INFINITY, PANGRAM),
        (130.0, PANGRAM),
        (130.0, "a\n\nThe quick brown fox jumps"),
    ] {
        let rich = laid_out(&RichText::new(content), width);
        let mut text = TextRenderObject::new(content.into(), 16.0, Color::BLACK);
        let view = Text::new(content).color(Color::BLACK).line_limit(None);
        text.update(&view);
        let size = text.layout(LayoutConstraints::loose(width, 1000.0));
        let mut rich_size = Layout::default();
        assert_eq!(
            rich_size.fit(&RichText::new(content), width),
            size,
            "{content}"
        );
        assert_eq!(rich.lines().len(), rich_size.lines().len());
    }
}

#[test]
fn pieces_do_not_change_where_lines_break_or_how_far_apart_they_are() {
    let whole = laid_out(&RichText::new(PANGRAM), 130.0);
    let (a, b) = PANGRAM.split_at(12);
    let split = laid_out(
        &RichText::new(a).span(TextSpan::new(b).color(Color::RED)),
        130.0,
    );
    assert_eq!(shown(&whole), shown(&split));
    let code = laid_out(&RichText::markdown("a `b` c\nd *e* **f**\ng"), 500.0);
    let tops: Vec<_> = code.lines().iter().map(|line| line.top).collect();
    assert_eq!(tops[1] - tops[0], tops[2] - tops[1]);
    assert_eq!(tops[1], whole.lines()[1].top);
}

#[test]
fn different_sizes_share_a_baseline() {
    let text = RichText::new("small ").span(TextSpan::new("LARGE").font_size(32.0));
    let layout = laid_out(&text, 1000.0);
    let line = &layout.lines()[0];
    let [small, large] = &line.fragments[..] else {
        panic!()
    };
    assert_eq!(line.baseline, large.ascent);
    assert!(small.ascent < large.ascent);
    assert_eq!(large.x, small.x + small.width);
}

#[test]
fn a_line_limit_ends_the_last_line_in_an_ellipsis() {
    let text =
        |limit| RichText::markdown("The quick **brown fox jumps** over\nthe dog").line_limit(limit);
    for width in [60.0, 90.0, 130.0, 1000.0] {
        for limit in 1..4 {
            let mut layout = laid_out(&text(Some(limit)), width);
            let size = layout.fit(&text(Some(limit)), width);
            let lines = shown(&layout);
            let all = shown(&laid_out(&text(None), width));
            assert!(size.width <= width);
            assert_eq!(lines.len(), limit.min(all.len()));
            assert_eq!(
                lines.last().unwrap().ends_with('…'),
                all.len() > limit,
                "{lines:?}"
            );
        }
    }
    // Not even the ellipsis fits.
    assert_eq!(shown(&laid_out(&text(Some(1)), 1.0)), [""]);
    // Several paragraphs that all fit: only the missing ones are pointed at.
    assert_eq!(
        shown(&laid_out(&text(Some(1)), 1000.0)),
        ["The quick brown fox jumps over…"]
    );
}

#[test]
fn lines_align_within_the_widest_one() {
    let text = RichText::new("wide line\nx");
    for (alignment, part) in [
        (TextAlignment::Leading, 0.0),
        (TextAlignment::Center, 0.5),
        (TextAlignment::Trailing, 1.0),
    ] {
        let layout = laid_out(&text.clone().alignment(alignment), 500.0);
        let [_, line] = layout.lines() else { panic!() };
        let mut again = Layout::default();
        let size = again.fit(&text, 500.0);
        let room = size.width - line.fragments[0].width;
        assert!((line.left - room * part).abs() < 0.01);
    }
}

#[test]
fn empty_text_and_empty_pieces_are_fine() {
    for text in [
        RichText::from_spans(Vec::<TextSpan>::new()),
        RichText::new(""),
        RichText::new("").text("").line_limit(Some(1)),
        RichText::new("\n").text("").text("\n"),
        RichText::markdown("[](a)**"),
    ] {
        for width in [0.0, 10.0, f32::INFINITY] {
            laid_out(&text, width);
        }
        Host::new(text);
    }
}

struct Host {
    pipeline: RenderingPipeline,
    screen: Vec<u32>,
}

impl Host {
    fn new(content: impl View + Clone) -> Self {
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("Test", content)
                .decorated(false)
                .size(Size::new(WIDTH as f32, HEIGHT as f32))
                .create_element(),
        );
        pipeline.layout_initial();
        let mut host = Self {
            pipeline,
            screen: Vec::new(),
        };
        host.frame();
        host
    }

    fn snapshot(&mut self) -> Option<Vec<u32>> {
        let PresentedFrame::Cpu { buffer, .. } = self.pipeline.render_for_present().unwrap() else {
            return None;
        };
        let pixel = |index| buffer.get_pixel((index % WIDTH) as u32, (index / WIDTH) as u32);
        Some((0..WIDTH * HEIGHT).map(|i| pixel(i).unwrap()).collect())
    }

    /// Present, and check that partial repainting left nothing stale.
    #[track_caller]
    fn frame(&mut self) {
        for _ in 0..3 {
            if let Some(screen) = self.snapshot() {
                self.screen = screen;
            }
        }
        self.pipeline.request_redraw();
        let full = self.snapshot().expect("a requested redraw presents");
        assert!(full == self.screen, "stale pixels");
    }

    #[track_caller]
    fn mouse(&mut self, event: MouseEvent) {
        self.pipeline.handle_event(&Event::Mouse(event));
        self.frame();
    }

    #[track_caller]
    fn click(&mut self, x: i32, y: i32) {
        self.mouse(MouseEvent::Moved { x, y });
        let button = MouseButton::Left;
        self.mouse(MouseEvent::ButtonPressed {
            button,
            x,
            y,
            click_count: 1,
        });
        self.mouse(MouseEvent::ButtonReleased {
            button,
            x,
            y,
            click_count: 1,
        });
    }

    #[track_caller]
    fn key(&mut self, keycode: KeyCode) {
        let modifiers = KeyModifiers::empty();
        for event in [
            KeyEvent::Pressed { keycode, modifiers },
            KeyEvent::Released { keycode, modifiers },
        ] {
            self.pipeline.handle_event(&Event::Keyboard(event));
        }
        self.frame();
    }

    fn tree(&self) -> AccessibilityTree {
        self.pipeline.accessibility_tree()
    }

    fn links(&self) -> Vec<AccessibilityNode> {
        let mut nodes = self.tree().nodes;
        nodes.retain(|node| node.properties.role == AccessibilityRole::Link);
        nodes
    }

    fn focused(&self) -> String {
        let tree = self.tree();
        tree.node(tree.focus).unwrap().properties.label.clone()
    }
}

type Log = Rc<RefCell<Vec<String>>>;

fn linked(source: &str) -> (RichText, Log) {
    let log = Log::default();
    let written = log.clone();
    let text = RichText::markdown(source)
        .on_link(move |address| written.borrow_mut().push(address.into()));
    (text, log)
}

fn middle(rect: Rect) -> (i32, i32) {
    (
        (rect.origin.x + rect.size.width * 0.5) as i32,
        (rect.origin.y + rect.size.height * 0.5) as i32,
    )
}

#[test]
fn links_follow_pointer_keyboard_and_assistive_technology() {
    let (text, log) = linked("Read [one](a) and [**two**](b) here");
    let mut host = Host::new(text);
    let links = host.links();
    let labels: Vec<_> = links.iter().map(|link| &link.properties.label).collect();
    assert_eq!(labels, ["one", "two"]);

    let rest = host.screen.clone();
    let (x, y) = middle(links[1].bounds);
    host.mouse(MouseEvent::Moved { x, y });
    assert!(host.screen != rest, "a link reacts to the pointer");
    host.click(x, y);
    assert_eq!(log.take(), ["b"]);
    // Pressing a link and releasing elsewhere does not follow it.
    host.mouse(MouseEvent::ButtonPressed {
        button: MouseButton::Left,
        x,
        y,
        click_count: 1,
    });
    host.mouse(MouseEvent::ButtonReleased {
        button: MouseButton::Left,
        x,
        y: 150,
        click_count: 1,
    });
    host.mouse(MouseEvent::Moved { x: 3, y: 150 });
    host.click(links[0].bounds.origin.x as i32 - 6, y);
    assert!(log.take().is_empty());

    let mut host = Host::new(linked("x").0);
    assert!(host.links().is_empty());
    let (text, log) = linked("Read [one](a) and [**two**](b) here");
    host = Host::new(text);
    host.key(KeyCode::Tab);
    assert_eq!(host.focused(), "one");
    host.key(KeyCode::Tab);
    assert_eq!(host.focused(), "two");
    host.key(KeyCode::Enter);
    assert_eq!(log.take(), ["b"]);

    let target = host.links()[0].id;
    host.pipeline
        .perform_accessibility_action(&AccessibilityActionRequest {
            target,
            action: AccessibilityAction::Activate,
        });
    assert_eq!(log.take(), ["a"]);
}

#[test]
fn a_link_across_lines_reacts_only_where_its_letters_are() {
    let (text, log) = linked("Some words [and a rather long link that wraps](a) end");
    let mut host = Host::new(text.frame(150.0, 150.0));
    let [link] = &host.links()[..] else { panic!() };
    let bounds = link.bounds;
    assert!(bounds.size.height > 40.0);
    // Left of where it starts on its first line there is other text.
    host.click(bounds.origin.x as i32 + 3, bounds.origin.y as i32 + 8);
    assert!(log.take().is_empty());
    let bottom = (bounds.origin.y + bounds.size.height) as i32;
    host.click(bounds.origin.x as i32 + 3, bottom - 8);
    assert_eq!(log.take(), ["a"]);
}

#[test]
fn links_in_a_disabled_view_do_nothing() {
    let (text, log) = linked("Read [one](a)");
    let mut host = Host::new(text.disabled(true));
    let [link] = &host.links()[..] else { panic!() };
    assert!(link.properties.disabled);
    let (x, y) = middle(link.bounds);
    host.click(x, y);
    host.key(KeyCode::Tab);
    host.key(KeyCode::Enter);
    assert!(log.take().is_empty());
}

#[derive(Clone)]
struct Changing(State<String>, Log);

impl View for Changing {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(crate::ComponentElement::new_with_builder(
            self.clone(),
            |view| {
                let log = view.1.clone();
                let text = view.0.get();
                let shown = text.clone();
                Box::new(VStack::new((
                    RichText::markdown(&text).on_link(move |address| {
                        log.borrow_mut()
                            .push(alloc::format!("{address} {}", shown.len()));
                    }),
                    Text::new("below"),
                )))
            },
        ))
    }

    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        alloc::vec![&self.0]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[test]
fn changed_text_moves_its_links_and_keeps_what_did_not_change() {
    let state = State::new(generate_state_id(), String::from("a [one](1)"));
    let log = Log::default();
    let mut host = Host::new(Changing(state.clone(), log.clone()));
    host.key(KeyCode::Tab);
    let before = host.links();
    state.set("a much longer text before [one](1), [new](2)".into());
    host.frame();
    let after = host.links();
    assert_eq!(after.len(), 2);
    assert_eq!(after[0].id, before[0].id);
    assert_ne!(after[0].bounds, before[0].bounds);
    assert_eq!(host.focused(), "one");
    // The callback is the one of the latest description.
    host.key(KeyCode::Enter);
    assert_eq!(log.take(), ["1 44"]);
    let (x, y) = middle(after[1].bounds);
    host.click(x, y);
    assert_eq!(log.take(), ["2 44"]);
    state.set("nothing".into());
    host.frame();
    assert!(host.links().is_empty());
}

#[test]
fn the_text_is_announced_as_a_whole_and_titles_as_headings() {
    let host = Host::new(RichText::markdown("**Hello** *world*").text_style(TextStyle::Title));
    let tree = host.tree();
    let heading = tree
        .nodes
        .iter()
        .find(|node| node.properties.role == AccessibilityRole::Heading)
        .unwrap();
    assert_eq!(heading.properties.label, "Hello world");
    assert_eq!(heading.properties.heading_level, 1);
}
