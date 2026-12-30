use super::blocks::{self, Block};
use super::highlight::{Kind, pieces};
use super::*;
use crate::accessibility::{AccessibilityNode, AccessibilityRole, AccessibilityTree};
use crate::pipeline::RenderingPipeline;
use crate::state::{State, generate_state_id};
use crate::views::{ScrollView, TextAlignment, Window};
use alloc::format;
use core::cell::RefCell;

/// The blocks in a short form.
fn outline(source: &str) -> String {
    fn all(blocks: &[Block]) -> String {
        let blocks: Vec<_> = blocks.iter().map(one).collect();
        blocks.join(" ")
    }
    fn one(block: &Block) -> String {
        match block {
            Block::Heading(level, text) => format!("h{level}({})", text.content()),
            Block::Paragraph(text) => format!("p({})", text.content()),
            Block::Code { language, text } => format!("code:{language}({text})"),
            Block::Quote(alert, blocks) => match alert {
                Some(alert) => format!("{alert:?}[{}]", all(blocks)),
                None => format!("quote[{}]", all(blocks)),
            },
            Block::List(list) => {
                let kind = list.start.map_or("ul".into(), |start| format!("ol{start}"));
                let items: Vec<_> = (list.items.iter())
                    .map(|item| {
                        let mark = item.checked.map_or("", |on| if on { "+" } else { "-" });
                        format!("{mark}{}", all(&item.blocks))
                    })
                    .collect();
                let loose = if list.loose { "~" } else { "" };
                format!("{kind}{loose}[{}]", items.join(" | "))
            }
            Block::Table(table) => {
                let rows: Vec<_> = (table.rows.iter())
                    .map(|row| {
                        let cells: Vec<_> = row.iter().map(RichText::content).collect();
                        cells.join(",")
                    })
                    .collect();
                format!("table[{}]", rows.join("/"))
            }
            Block::Image { address, alt } => format!("image({address},{alt})"),
            Block::Rule => "rule".into(),
        }
    }
    all(&blocks::parse(source))
}

#[track_caller]
fn check(source: &str, expected: &str) {
    assert_eq!(outline(source), expected, "{source}");
}

#[test]
fn headings_and_paragraphs() {
    check(
        "# One\ntext\n## Two ##\n#no",
        "h1(One) p(text) h2(Two) p(#no)",
    );
    check("Title\n===\nOther\n---\n\n---", "h1(Title) h2(Other) rule");
    check(
        "one\ntwo\n\nthree  \nfour\\\nfive",
        "p(one two) p(three\nfour\nfive)",
    );
    check("日本語の\n文章と\nEnglish", "p(日本語の文章と English)");
    check("#\n####### seven", "h1() p(####### seven)");
    check("a\n***\nb", "p(a) rule p(b)");
    check("![A cat](cat.png \"Title\")", "image(cat.png,A cat)");
    check("", "");
}

#[test]
fn lists() {
    check("- a\n- b\n  c\n- d", "ul[p(a) | p(b c) | p(d)]");
    check("3. a\n4. b\n\ntext", "ol3[p(a) | p(b)] p(text)");
    check("- a\n\n- b", "ul~[p(a) | p(b)]");
    check(
        "- a\n  - b\n    - c\n- d",
        "ul[p(a) ul[p(b) ul[p(c)]] | p(d)]",
    );
    check("- [x] done\n- [ ] open", "ul[+p(done) | -p(open)]");
    check("1. a\n\n   more\n2. b", "ol1~[p(a) p(more) | p(b)]");
    check("- a\n* b", "ul[p(a)] ul[p(b)]");
    check("text\n- a", "p(text) ul[p(a)]");
    check("In\n2026. a", "p(In 2026. a)");
    check("- a\nlazy\n\nafter", "ul[p(a lazy)] p(after)");
    check(
        "1. a\n```sh\nls\n```\n2. b",
        "ol1[p(a)] code:sh(ls) ol2[p(b)]",
    );
    check("-\n- a\n-b", "ul[ | p(a -b)]");
    check(
        "1. ```rust\n   fn a() {}\n   ```",
        "ol1[code:rust(fn a() {})]",
    );
    // Found by a loose look only: an empty line before a deeper list.
    check("- a\n\n  - b\n- c", "ul~[p(a) ul[p(b)] | p(c)]");
}

#[test]
fn quotes_and_code() {
    check("> a\n> b\nc\n\nd", "quote[p(a b c)] p(d)");
    check(
        "> - a\n> - b\n>\n> > c",
        "quote[ul[p(a) | p(b)] quote[p(c)]]",
    );
    check("> [!WARNING]\n> Hot", "Warning[p(Hot)]");
    check(
        "```rust ignore\nlet a = 1;\n\n  b\n```\nx",
        "code:rust(let a = 1;\n\n  b) p(x)",
    );
    check("~~~\n```\n~~~", "code:(```)");
    check("```\nnot closed", "code:(not closed)");
    check("    a\n\n      b\n\nc", "code:(a\n\n  b) p(c)");
    check("\tcode", "code:(code)");
    check("```\n[a]: b\n```", "code:([a]: b)");
}

#[test]
fn tables() {
    let source = "| Name | Size |\n|:-----|-----:|\n| a \\| b | 1 |\n| c |\n\nend";
    check(source, "table[Name,Size/a | b,1/c,] p(end)");
    let Block::Table(table) = &blocks::parse(source)[0] else {
        panic!("a table");
    };
    let expected = [TextAlignment::Leading, TextAlignment::Trailing];
    assert_eq!(table.columns, expected);
    check("a | b\n--- | ---\n1 | 2", "table[a,b/1,2]");
    check("a | b\n--- | --- | ---", "p(a | b --- | --- | ---)");
}

#[test]
fn addresses_can_be_given_elsewhere() {
    let blocks = blocks::parse("[The Guide][g], [g] and [no]\n\n[G]: https://example.com 'x'");
    let [Block::Paragraph(text)] = blocks.as_slice() else {
        panic!("one paragraph");
    };
    assert_eq!(text.content(), "The Guide, g and [no]");
    let links = text.spans().iter().filter_map(TextSpan::link_address);
    assert_eq!(links.collect::<Vec<_>>(), ["https://example.com"; 2]);
}

#[test]
fn only_a_whole_definition_is_left_out() {
    check("[Note]: this is important", "p([Note]: this is important)");
    check(
        "See the results\n[1]: measured in 2020",
        "p(See the results [1]: measured in 2020)",
    );
    // A paragraph goes on, whatever it looks like.
    check("Results\n[1]: measured", "p(Results [1]: measured)");
    check("- a\n[b]: c", "ul[p(a [b]: c)]");
    check(
        "[a]: b \"c\" d\n\n[a]: b \"c",
        "p([a]: b \"c\" d) p([a]: b \"c)",
    );
    check("[a]: b(c)\n[d]: <e f> (g)\n[h]: i 'j k'  ", "");
    check("[a]: <b", "");
    check("# T\n[a]: b\n\nT\n===\n[c]: d", "h1(T) h1(T)");
    check("```\nx\n```\n[a]: b\n---\n[c]: d", "code:(x) rule");
    check(
        "<!-- Links -->\n[a]: b\n[c]: d\n\ne",
        "p(<!-- Links -->) p(e)",
    );
    // Nothing gets lost with tabs either.
    check("-\t# T\n[a]: b\n\n[a]", "ul[h1(T)] p(a)");
}

#[test]
fn only_a_paragraph_goes_on_without_its_mark() {
    check("> # Title\nBody", "quote[h1(Title)] p(Body)");
    check("> Title\n> ===\nBody", "quote[h1(Title)] p(Body)");
    check("> ---\nBody", "quote[rule] p(Body)");
    check("> ```\n> a\n> ```\nBody", "quote[code:(a)] p(Body)");
    check("> ```\n> a\nBody", "quote[code:(a)] p(Body)");
    check("> > # T\nBody", "quote[quote[h1(T)]] p(Body)");
    check("> - # T\nBody", "quote[ul[h1(T)]] p(Body)");
    check("1. ```sh\n   ls\n   ```\nThen", "ol1[code:sh(ls)] p(Then)");
    check("- # T\nBody\n- b", "ul[h1(T)] p(Body) ul[p(b)]");
    check("- a\n\n      code\nBody", "ul[p(a) code:(code)] p(Body)");
    // These do.
    check("> > a\nb", "quote[quote[p(a b)]]");
    check("> - a\nb", "quote[ul[p(a b)]]");
    check("> a\n>     b\nc", "quote[p(a b c)]");
    check("> In\n> 2026.\nb", "quote[p(In 2026. b)]");
    check("- # T\n  a\nb", "ul[h1(T) p(a b)]");
}

#[test]
fn any_text_is_read_in_little_time() {
    let hard = [
        "> ".repeat(20_000),
        "- ".repeat(20_000),
        "[".repeat(50_000),
        "- a\n".repeat(20_000),
        "\n- a\n\n".repeat(10_000),
        "a | b\n".repeat(20_000),
        "```\n~~~\n".repeat(20_000),
        "[a]: b\n".repeat(20_000),
        "[".repeat(50_000) + &"]".repeat(50_000) + "\n\n[a]: b",
        "- ".repeat(20_000) + "a",
        "> a\nb\n".repeat(20_000),
        "> ".repeat(24) + &"a\nb\n".repeat(20_000),
        String::from("[a]: b ") + &"\"".repeat(50_000),
        "*a _b `c ~~d [e](f ".repeat(5_000),
        (0..400)
            .map(|depth| format!("{}- a\n", "  ".repeat(depth)))
            .collect(),
    ];
    for source in &hard {
        blocks::parse(source);
        assert!(blocks::parts(&source.as_str().into()).len() <= 10_000);
    }
    // Every piece of a document is a document.
    let source =
        "# あ\n> - [x] `b`\n>\n> | c | d |\n> |---|:-:|\n> | é | \n```rust\n'a' '\\é \"x\\\n";
    for (from, _) in source.char_indices() {
        for (to, _) in source[from..].char_indices() {
            let part = &source[from..from + to];
            blocks::parse(part);
            pieces("rust", part);
            pieces("python", part);
        }
    }
}

#[test]
fn code_is_colored_by_kind() {
    let kinds = |language: &str, code: &str| -> Vec<(Kind, String)> {
        (pieces(language, code).into_iter())
            .map(|(kind, text)| (kind, text.trim().to_string()))
            .filter(|(kind, _)| *kind != Kind::Plain)
            .collect()
    };
    let found = kinds(
        "rust",
        "fn run<'a>(x: &'a Path) -> u8 { b'\\n'; 12 } // \"end\"",
    );
    let expected = [
        (Kind::Keyword, "fn"),
        (Kind::Type, "Path"),
        (Kind::Text, "'\\n'"),
        (Kind::Number, "12"),
        (Kind::Comment, "// \"end\""),
    ];
    assert_eq!(found, expected.map(|(kind, text)| (kind, text.into())));
    let found = kinds("PY", "def f():\n  return \"a # b\"  # c");
    let expected = [
        (Kind::Keyword, "def"),
        (Kind::Function, "f"),
        (Kind::Keyword, "return"),
        (Kind::Text, "\"a # b\""),
        (Kind::Comment, "# c"),
    ];
    assert_eq!(found, expected.map(|(kind, text)| (kind, text.into())));
    assert!(kinds("unknown", "fn \"a\"").is_empty());
    // Nothing gets lost.
    let code = "SELECT * FROM a -- b\n'c";
    let all: String = pieces("sql", code)
        .into_iter()
        .map(|(_, text)| text)
        .collect();
    assert_eq!(all, code);
}

struct Host {
    pipeline: RenderingPipeline,
    tree: Option<AccessibilityTree>,
}

impl Host {
    fn new(view: impl View + Clone, width: f32) -> Self {
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("Test", view)
                .decorated(false)
                .size(crate::geometry::Size::new(width, 400.0))
                .create_element(),
        );
        pipeline.layout_initial();
        let mut host = Self {
            pipeline,
            tree: None,
        };
        host.frame();
        host
    }

    fn frame(&mut self) {
        self.pipeline.render_for_present();
        self.tree = Some(self.pipeline.accessibility_tree());
    }

    fn find(&self, label: &str) -> AccessibilityNode {
        let nodes = &self.tree.as_ref().unwrap().nodes;
        let node = nodes.iter().find(|node| node.properties.label == label);
        node.unwrap_or_else(|| panic!("no {label}")).clone()
    }
}

#[test]
fn text_wraps_next_to_marks_and_in_tables() {
    let source = "# Title\n\n- A long item that needs more than one line here\n\n\
        | Key | What it is |\n|--|--|\n| a | A long explanation that has to wrap |";
    let host = Host::new(MarkdownView::new(source), 200.0);
    let title = host.find("Title");
    assert_eq!(title.properties.role, AccessibilityRole::Heading);
    let item = host
        .find("A long item that needs more than one line here")
        .bounds;
    assert!(item.left() > 10.0 && item.right() <= 200.0, "{item:?}");
    assert!(item.size.height > 30.0, "{item:?}");
    let cell = host.find("A long explanation that has to wrap").bounds;
    assert!(cell.right() <= 200.0 && cell.size.height > 30.0, "{cell:?}");
    let key = host.find("a").bounds;
    assert_eq!(key.top(), cell.top());
    assert!(key.left() < cell.left() && key.top() > item.bottom());
}

#[test]
fn marks_stay_inside_at_any_size() {
    for size in [10.0, 26.0, 32.0, 48.0, 80.0] {
        for source in ["- [x] a", "- [ ] a", "- a", "- - a", "- - - a"] {
            let view = MarkdownView::new(source).font_size(size).padding(100.0);
            let mut host = Host::new(view, 600.0);
            host.pipeline.request_redraw();
            let buffer = host.pipeline.render().unwrap();
            let empty = buffer.get_pixel(0, 0);
            let outside = (0..400)
                .flat_map(|y| (0..100).map(move |x| (x, y)))
                .find(|&(x, y)| buffer.get_pixel(x, y) != empty);
            assert_eq!(outside, None, "{source} at {size}");
        }
    }
}

#[test]
fn a_document_that_grows_keeps_its_place() {
    #[derive(Clone)]
    struct Chat(State<String>);
    impl View for Chat {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(ComponentElement::new_with_builder(self.clone(), |chat| {
                let text = MarkdownView::new(chat.0.get());
                Box::new(ScrollView::new(text))
            }))
        }
        fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
            alloc::vec![&self.0]
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }
    let text = State::new(generate_state_id(), String::from("First\n\n```rust\nlet a"));
    let mut host = Host::new(Chat(text.clone()), 300.0);
    let first = host.find("First").bounds;
    host.find("let a");
    text.set("First\n\n```rust\nlet a = 1;\n```\n\nLast".into());
    host.frame();
    assert_eq!(host.find("First").bounds, first);
    assert!(host.find("Last").bounds.top() > host.find("let a = 1;").bounds.bottom());
}

#[test]
fn links_go_to_the_application() {
    use crate::event::{Event, MouseButton, MouseEvent};
    let followed: Rc<RefCell<Vec<String>>> = Rc::default();
    let log = Rc::clone(&followed);
    let view = MarkdownView::new("- [Next](page:2)")
        .on_link(move |address| log.borrow_mut().push(address.into()));
    let mut host = Host::new(view, 300.0);
    let at = host.find("Next").bounds;
    let (x, y) = (at.left() as i32 + 4, at.top() as i32 + 6);
    let (button, click_count) = (MouseButton::Left, 1);
    host.pipeline
        .handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
            button,
            x,
            y,
            click_count,
        }));
    host.pipeline
        .handle_event(&Event::Mouse(MouseEvent::ButtonReleased {
            button,
            x,
            y,
            click_count,
        }));
    assert_eq!(*followed.borrow(), ["page:2"]);
}

#[test]
fn the_same_document_is_left_alone() {
    let view = MarkdownView::new("Text");
    assert!(MarkdownView::new("Text").is_unchanged_from(&view));
    assert!(
        !MarkdownView::new("Text")
            .font_size(20.0)
            .is_unchanged_from(&view)
    );
    assert!(!MarkdownView::new("Other").is_unchanged_from(&view));
    assert!(
        !MarkdownView::new("Text")
            .on_link(|_| {})
            .is_unchanged_from(&view)
    );
}

#[test]
fn only_the_part_that_changed_is_read_again() {
    let parts = |source: &str| blocks::parts(&source.into());
    let source = "# A\n\ntext\nmore\n\n- a\n\n- b\n\n  c\n\n```\nx\n\ny\n```\n\n---\n\nend [g]";
    let before = parts(source);
    let texts: Vec<_> = before.iter().map(|part| part.text().trim_end()).collect();
    let expected = [
        "# A",
        "text\nmore",
        "- a\n\n- b\n\n  c",
        "```\nx\n\ny\n```",
        "---",
        "end [g]",
    ];
    assert_eq!(texts, expected);
    assert!(before[4].is_rule && !before[3].is_rule);
    let after = parts(&(String::from(source) + " more"));
    let same = before
        .iter()
        .zip(&after)
        .take_while(|(old, new)| old == new);
    assert_eq!(same.count(), 5);
    // An address changes the parts that can name it.
    let after = parts(&(String::from(source) + "\n\n[g]: x"));
    assert_eq!(after.len(), before.len());
    assert!(after[..5] == before[..5] && after[5] != before[5]);
}

#[test]
fn a_long_document_is_read_where_it_is_looked_at() {
    let source: String = (0..2000)
        .map(|index| format!("## Title {index}\n\nText\n\n"))
        .collect();
    let host = Host::new(
        ScrollView::new(MarkdownView::new(source).padding(10.0)),
        300.0,
    );
    host.find("Title 3");
    let nodes = host.tree.as_ref().unwrap().nodes.len();
    assert!(nodes < 200, "{nodes}");
}
