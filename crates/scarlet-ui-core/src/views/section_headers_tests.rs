use super::*;
use crate::accessibility::{AccessibilityAction, AccessibilityRole};
use crate::buffer::Buffer;
use crate::color::Color;
use crate::event::{Event, KeyCode, MouseEvent, ScrollSource, WheelPhase};
use crate::pipeline::RenderingPipeline;
use crate::renderer::{BackendFrame, CpuPaintRenderer, PaintBackend, PaintContext};
use crate::state::State;
use crate::testing::layout_probe::LayoutProbe;
use crate::view::ViewExt;
use crate::views::list_host::{Host, PLAIN, SHIFT, state};
use crate::views::{
    Button, LazyVStack, ListView, Rectangle, ScrollView, Spacer, Text, TextField, VStack, Window,
};
use alloc::collections::BTreeSet;
use alloc::string::String;

/// Ten items of 20 points under each header of 30.
const SECTION: f32 = 230.0;

fn color(id: usize) -> Color {
    Color::rgb((id * 7 % 256) as u8, (id * 31 % 256) as u8, 90)
}

fn header_color(section: usize) -> Color {
    Color::rgb(250, 200, (section * 40 % 256) as u8)
}

fn plain_list(items: &State<Vec<usize>>, last: &State<Option<usize>>) -> ListView<usize> {
    ListView::new(items.clone(), last.clone(), 20.0, |_, id, _| {
        Rectangle::new().fill(color(id))
    })
    .item_key(|id| (*id).into())
    .section_headers(
        30.0,
        |id| *id / 10,
        |section| Rectangle::new().fill(header_color(*section)),
    )
}

fn list(items: &State<Vec<usize>>, last: &State<Option<usize>>) -> ListView<usize> {
    plain_list(items, last).sticky_headers(true)
}

fn find<'a>(
    element: &'a dyn Element,
    wanted: &dyn Fn(&dyn Element) -> bool,
) -> Option<&'a dyn Element> {
    if wanted(element) {
        return Some(element);
    }
    (element.children().iter()).find_map(|child| find(child.as_ref(), wanted))
}

fn layer(pipeline: &RenderingPipeline) -> Option<&HeaderLayerElement> {
    let root = pipeline.element_tree().root().unwrap();
    HeaderLayerElement::of(find(root, &|it| HeaderLayerElement::of(it).is_some())?)
}

/// The sections of the mounted headers and where they are.
fn placed(pipeline: &RenderingPipeline) -> Vec<(usize, f32)> {
    let layer = layer(pipeline).unwrap();
    (layer.children.iter().enumerate())
        .map(|(index, child)| (layer.first + index, child.position().y))
        .collect()
}

fn at(pipeline: &RenderingPipeline, section: usize) -> f32 {
    let placed = placed(pipeline);
    placed.iter().find(|(it, _)| *it == section).unwrap().1
}

fn wheel(pipeline: &mut RenderingPipeline, delta: i32) {
    pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
        x: 20,
        y: 60,
        delta_x: 0,
        delta_y: delta,
        phase: WheelPhase::Moved,
        source: ScrollSource::Trackpad,
    }));
}

fn scroll(host: &mut Host, delta: i32) {
    wheel(&mut host.pipeline, delta);
    host.frame();
}

fn scrolled(pipeline: &RenderingPipeline) -> f32 {
    let root = pipeline.element_tree().root().unwrap();
    let scroll = find(root, &|it| {
        (it.children().get(1)).is_some_and(|it| HeaderLayerElement::of(it.as_ref()).is_some())
            || it.type_name_debug().contains("ScrollViewRenderObject")
    });
    -scroll.unwrap().children()[0].position().y
}

#[test]
fn places_items_among_headers() {
    let headers = SectionHeaders::new(
        vec![2, 5, 5, 90],
        8,
        30.0,
        Rc::new(|_| Box::new(Spacer::new())),
    );
    assert_eq!(headers.starts, [2, 5]);
    assert_eq!(headers.total(), 60.0);
    for (y, expected) in [
        (0.0, (0, false)),
        (39.0, (1, false)),
        (40.0, (2, true)),
        (69.0, (2, true)),
        (70.0, (2, false)),
        (129.0, (4, false)),
        (130.0, (5, true)),
        (160.0, (5, false)),
        (199.0, (6, false)),
    ] {
        assert_eq!(headers.item_at(y, 20.0), expected, "at {y}");
    }
    assert_eq!(headers.section(1, 8), 0..2);
    assert_eq!(headers.section(4, 8), 2..5);
    assert_eq!(headers.section(7, 8), 5..8);
}

#[test]
fn a_header_stays_until_the_next_one_pushes_it_out() {
    let items = state((0..100).collect());
    let mut host = Host::new(list(&items, &state(None)));
    assert_eq!(at(&host.pipeline, 0), 0.0);
    assert_eq!(at(&host.pipeline, 1), SECTION);
    scroll(&mut host, -100);
    assert_eq!(at(&host.pipeline, 0), 0.0);
    assert_eq!(at(&host.pipeline, 1), 130.0);
    scroll(&mut host, -110);
    assert_eq!(at(&host.pipeline, 0), -10.0, "pushed out");
    assert_eq!(at(&host.pipeline, 1), 20.0);
    scroll(&mut host, -30);
    assert_eq!(at(&host.pipeline, 1), 0.0);
    scroll(&mut host, 30);
    assert_eq!(at(&host.pipeline, 0), -10.0, "and back");
    scroll(&mut host, -100_000);
    assert_eq!(scrolled(&host.pipeline), 10.0 * SECTION - 300.0);
    assert_eq!(at(&host.pipeline, 9), 70.0);
    assert_eq!(at(&host.pipeline, 8), 0.0);
}

#[test]
fn scrolling_neither_builds_nor_lays_out() {
    let (rows, headers) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let built = Rc::new(Cell::new(0));
    let view = {
        let (rows, headers, built) = (rows.clone(), headers.clone(), built.clone());
        LazyVStack::new(50_000, 20.0, move |_| LayoutProbe(rows.clone())).section_headers(
            (0..5_000).map(|section| section * 10),
            30.0,
            move |_| {
                built.set(built.get() + 1);
                LayoutProbe(headers.clone())
            },
        )
    };
    let mut host = Host::new(ScrollView::new(view).sticky_headers(true));
    scroll(&mut host, -40_000);
    for calls in [&rows, &headers, &built] {
        calls.set(0);
    }
    // Rows are kept 512 points around, so some steps bring none.
    let mut idle = 0;
    for _ in 0..40 {
        let before = rows.get();
        scroll(&mut host, -3);
        idle += usize::from(rows.get() == before && headers.get() == 0);
    }
    assert!(idle > 25, "{idle}");
    assert!(rows.get() <= 7, "{}", rows.get());
    assert!(built.get() <= 1 && headers.get() <= 1);
    assert!(placed(&host.pipeline).len() < 10);
}

#[test]
fn rows_of_mixed_heights_have_sticky_headers_too() {
    let view = LazyVStack::fitting(200, 40.0, |index| {
        Rectangle::new()
            .fill(color(index))
            .frame(300.0, 10.0 + (index % 5) as f32 * 13.0)
    })
    .section_headers((0..200).step_by(20), 30.0, |section| {
        Rectangle::new().fill(header_color(section))
    });
    // Twenty rows are 720 points high.
    let mut host = Host::new(ScrollView::new(view).sticky_headers(true));
    scroll(&mut host, -600);
    assert_eq!(at(&host.pipeline, 0), 0.0);
    let next = at(&host.pipeline, 1);
    assert_eq!(next, 750.0 - scrolled(&host.pipeline));
    scroll(&mut host, -(next as i32) + 10);
    assert_eq!(at(&host.pipeline, 1), 10.0);
    assert_eq!(at(&host.pipeline, 0), -20.0);
    // What was assumed above is corrected without moving what is visible.
    for _ in 0..60 {
        let before = placed(&host.pipeline);
        scroll(&mut host, -37);
        for (section, y) in placed(&host.pipeline) {
            assert!(y >= 0.0 || section + 1 < 10);
            if let Some((_, old)) = before.iter().find(|(it, _)| *it == section)
                && *old > 40.0
                && y > 0.0
            {
                assert_eq!(old - y, 37.0);
            }
        }
    }
}

#[test]
fn without_being_sticky_they_scroll_along() {
    let items = state((0..100).collect());
    let selected = state(BTreeSet::new());
    let view = plain_list(&items, &state(None)).multiple_selection(selected.clone(), |id| *id);
    let mut host = Host::new(view);
    assert!(layer(&host.pipeline).is_none());
    host.click((50, 45), PLAIN);
    assert_eq!(selected.get(), BTreeSet::from([0]));
    host.click((50, 15), PLAIN);
    assert_eq!(selected.get(), BTreeSet::from([0]), "nothing to select");
    scroll(&mut host, -SECTION as i32);
    host.click((50, 35), PLAIN);
    assert_eq!(selected.get(), BTreeSet::from([10]));
}

#[test]
fn a_header_is_not_the_row_below_it() {
    let items = state((0..100).collect());
    let selected = state(BTreeSet::new());
    let view = list(&items, &state(None)).multiple_selection(selected.clone(), |id| *id);
    let mut host = Host::new(view);
    scroll(&mut host, -100);
    host.click((50, 15), PLAIN);
    assert_eq!(selected.get(), BTreeSet::new());
    // 100 + 35 - 30 is in the sixth row.
    host.click((50, 35), PLAIN);
    assert_eq!(selected.get(), BTreeSet::from([5]));
    host.tap((50, 15));
    assert_eq!(selected.get(), BTreeSet::from([5]));
}

#[test]
fn the_selection_does_not_hide_below_a_header() {
    let items = state((0..100).collect());
    let last = state(None);
    let mut host = Host::new(list(&items, &last).keyboard_selection(true));
    host.click((50, 50), PLAIN);
    last.set(Some(14));
    host.frame();
    for _ in 0..30 {
        host.key(KeyCode::Down, PLAIN);
    }
    assert_eq!(last.get(), Some(44));
    let row = |index: usize| (index / 10) as f32 * SECTION + 30.0 + (index % 10) as f32 * 20.0;
    assert_eq!(scrolled(&host.pipeline), row(44) + 20.0 - 300.0);
    while last.get() != Some(27) {
        host.key(KeyCode::Up, PLAIN);
    }
    assert_eq!(scrolled(&host.pipeline), row(27) - 30.0);
    // The first row of a section shows its header.
    while last.get() != Some(20) {
        host.key(KeyCode::Up, PLAIN);
    }
    assert_eq!(scrolled(&host.pipeline), 2.0 * SECTION);
    assert_eq!(at(&host.pipeline, 2), 0.0);
    // A page is what can be seen below the header.
    host.key(KeyCode::PageDown, PLAIN);
    assert_eq!(last.get(), Some(33));
    // Without staying in view a header hides nothing.
    let mut host = Host::new(plain_list(&items, &last));
    last.set(Some(27));
    host.frame();
    scroll(&mut host, -100_000);
    last.set(Some(26));
    host.frame();
    assert_eq!(scrolled(&host.pipeline), row(26));
    last.set(Some(20));
    host.frame();
    assert_eq!(scrolled(&host.pipeline), row(20) - 30.0);
}

fn titles(pipeline: &RenderingPipeline) -> Vec<String> {
    let tree = pipeline.accessibility_tree();
    let named = tree.nodes.iter().filter(|node| {
        matches!(
            node.properties.role,
            AccessibilityRole::Heading | AccessibilityRole::ListItem
        )
    });
    named
        .map(|node| match node.properties.position {
            Some((row, _)) => alloc::format!("{row}"),
            None => node.properties.label.clone(),
        })
        .collect()
}

#[test]
fn headers_are_read_before_their_items() {
    for sticky in [true, false] {
        let items = state((0..30).collect::<Vec<usize>>());
        let view = ListView::new(items, state(None), 40.0, |_, id: usize, _| {
            Text::new(alloc::format!("Item {id}")).frame(f32::INFINITY, 40.0)
        })
        .section_headers(
            30.0,
            |id| *id / 3,
            |section| Text::new(alloc::format!("Section {section}")),
        )
        .sticky_headers(sticky);
        let mut host = Host::new(view);
        let titles = titles(&host.pipeline);
        assert_eq!(
            titles[..9],
            [
                "Section 0",
                "0",
                "1",
                "2",
                "Section 1",
                "3",
                "4",
                "5",
                "Section 2"
            ]
        );
        // They are among the items, and are not part of one.
        let tree = host.pipeline.accessibility_tree();
        let list = (tree.nodes.iter())
            .find(|node| node.properties.role == AccessibilityRole::List)
            .unwrap();
        let first = tree.node(list.children[0]).unwrap();
        assert_eq!(first.properties.role, AccessibilityRole::Heading);
        let item = tree.node(list.children[1]).unwrap();
        assert_eq!(item.children.len(), 1);
        assert_eq!(item.bounds.size.height, 40.0);
        assert_eq!(item.bounds.top(), 30.0);

        // Scrolling to an item leaves it free.
        scroll(&mut host, -600);
        let item = host
            .items()
            .into_iter()
            .find(|item| item.bounds.top() < -150.0);
        let item = item.unwrap();
        assert!(host.act(&item, AccessibilityAction::ScrollIntoView));
        let now = host.pipeline.accessibility_tree();
        let top = now.node(item.id).unwrap().bounds.top();
        assert_eq!(top, if sticky { 30.0 } else { 0.0 });
    }
}

#[test]
fn tab_goes_through_headers_and_rows_in_order() {
    let view = LazyVStack::new(60, 40.0, |index| Button::new(alloc::format!("{index}")))
        .section_headers((0..60).step_by(3), 30.0, |section| {
            Button::new(alloc::format!("Section {section}"))
        });
    let mut host = Host::new(ScrollView::new(view).sticky_headers(true));
    let mut reached = Vec::new();
    for _ in 0..14 {
        host.key(KeyCode::Tab, PLAIN);
        let tree = host.pipeline.accessibility_tree();
        let node = tree.node(tree.focus).unwrap();
        reached.push(node.properties.label.clone());
        assert!(node.bounds.bottom() <= 300.0, "{node:?}");
    }
    let expected = [
        "Section 0",
        "0",
        "1",
        "2",
        "Section 1",
        "3",
        "4",
        "5",
        "Section 2",
        "6",
        "7",
        "8",
        "Section 3",
        "9",
    ];
    assert_eq!(reached, expected);
    // Backwards each comes out from below the header.
    for _ in 0..8 {
        host.key(KeyCode::Tab, SHIFT);
        let tree = host.pipeline.accessibility_tree();
        let node = tree.node(tree.focus).unwrap();
        let is_header = node.properties.label.starts_with("Section");
        let top = if is_header { 0.0 } else { 30.0 };
        assert!(node.bounds.top() >= top, "{node:?}");
        assert!(node.bounds.bottom() <= 300.0, "{node:?}");
    }
}

#[test]
fn the_caret_comes_out_from_below_a_header() {
    let texts: Vec<_> = (0..40).map(|_| state(String::new())).collect();
    let view = LazyVStack::new(40, 40.0, move |index| TextField::new(texts[index].clone()))
        .section_headers([0, 20], 30.0, |_| Rectangle::new());
    let mut host = Host::new(ScrollView::new(view).sticky_headers(true));
    scroll(&mut host, -55);
    // The first row that shows has 15 points left below the header.
    host.click((50, 38), PLAIN);
    let caret = |host: &Host| {
        host.pipeline
            .focused_text_input_state()
            .unwrap()
            .cursor_rect
    };
    assert!(caret(&host).top() < 30.0);
    host.pipeline
        .handle_event(&Event::InputPanelOcclusionChanged {
            occlusion: Some(Rect::from_xywh(0.0, 200.0, 300.0, 100.0)),
        });
    host.frame();
    assert_eq!(caret(&host).top(), 30.0);
}

#[test]
fn headers_follow_the_items() {
    let items = state((0..100).collect::<Vec<usize>>());
    let mut host = Host::new(list(&items, &state(None)));
    scroll(&mut host, -300);
    let before = at(&host.pipeline, 2);
    // Two more sections above, which leaves what is visible in its place.
    items.set((1000..1020).chain(0..100).collect());
    host.frame();
    assert_eq!(at(&host.pipeline, 4), before);
    assert_eq!(at(&host.pipeline, 3), 0.0);
    items.set((0..5).collect());
    host.frame();
    assert_eq!(placed(&host.pipeline), [(0, 0.0)]);
    items.set(Vec::new());
    host.frame();
    assert_eq!(placed(&host.pipeline), []);
    items.set((0..100).collect());
    host.frame();
    assert_eq!(at(&host.pipeline, 1), SECTION);
}

#[test]
fn a_header_that_says_something_else_is_drawn_in_the_same_frame() {
    let items = state((0..100usize).map(|id| (id, 0)).collect::<Vec<_>>());
    let view = ListView::new(items.clone(), state(None), 20.0, |_, _, _| Spacer::new())
        .section_headers(
            30.0,
            |(id, kind)| (id / 10, *kind),
            |(_, kind)| Rectangle::new().fill(header_color(*kind)),
        )
        .sticky_headers(true);
    let mut host = Host::new(view);
    items.update(|items| items.iter_mut().take(10).for_each(|item| item.1 = 3));
    let (buffer, _) = host.pipeline.render_with_damage().unwrap();
    assert_eq!(buffer.get_pixel(50, 10), Some(header_color(3).to_bgra()));
    assert_eq!(buffer.get_pixel(50, 240), Some(header_color(0).to_bgra()));
}

#[test]
fn the_same_view_can_be_shown_twice() {
    let stack = LazyVStack::new(100, 20.0, |_| Spacer::new()).section_headers(
        (0..100).step_by(10),
        30.0,
        |_| Spacer::new(),
    );
    let one = ScrollView::new(stack).sticky_headers(true);
    let mut host = Host::new(VStack::new((
        one.clone().frame(300.0, 150.0),
        one.frame(300.0, 150.0),
    )));
    scroll(&mut host, -100);
    let root = host.pipeline.element_tree().root().unwrap();
    let mut layers = Vec::new();
    fn collect<'a>(element: &'a dyn Element, layers: &mut Vec<&'a HeaderLayerElement>) {
        layers.extend(HeaderLayerElement::of(element));
        (element.children().iter()).for_each(|child| collect(child.as_ref(), layers));
    }
    collect(root, &mut layers);
    let second: Vec<_> = (layers.iter())
        .map(|it| it.children[1].position().y)
        .collect();
    assert_eq!(second, [SECTION - 100.0, SECTION]);
}

#[test]
fn headers_of_a_view_inside_do_not_go_to_the_one_around() {
    let inside =
        LazyVStack::new(20, 20.0, |_| Spacer::new())
            .section_headers([0, 10], 30.0, |_| Spacer::new());
    let inside = ScrollView::new(inside).frame(300.0, 100.0);
    let outside =
        LazyVStack::new(50, 100.0, move |_| inside.clone())
            .section_headers([0], 30.0, |_| Spacer::new());
    let host = Host::new(ScrollView::new(outside).sticky_headers(true));
    assert_eq!(placed(&host.pipeline), [(0, 0.0)]);
}

#[test]
fn moved_items_stay_in_their_section() {
    let items = state((0..30).collect::<Vec<usize>>());
    let last = state(Some(9));
    let view = list(&items, &last)
        .keyboard_selection(true)
        .reorderable(true);
    let mut host = Host::new(view);
    host.click((50, 220), PLAIN);
    last.set(Some(9));
    host.frame();
    let alt = crate::event::KeyModifiers { alt: true, ..PLAIN };
    host.key(KeyCode::Down, alt);
    assert_eq!(items.get()[8..12], [8, 9, 10, 11]);
    host.key(KeyCode::Up, alt);
    assert_eq!(items.get()[8..12], [9, 8, 10, 11]);
    assert_eq!(last.get(), Some(8));
    // Dragged over the next header and its items, it stays at the end.
    use crate::event::MouseButton::Left;
    host.mouse(Left, true, (50, 60), 1);
    let mut y = 60;
    while y < 290 {
        y += 5;
        host.pipeline
            .handle_event(&Event::Mouse(MouseEvent::Moved { x: 50, y }));
        host.frame();
    }
    host.mouse(Left, false, (50, 290), 1);
    assert_eq!(items.get()[..12], [0, 2, 3, 4, 5, 6, 7, 9, 8, 1, 10, 11]);
}

struct Capture {
    retained: bool,
    renderer: CpuPaintRenderer,
    pixels: Rc<RefCell<Buffer>>,
}

impl PaintBackend for Capture {
    fn supports_retained_display_lists(&self) -> bool {
        self.retained
    }

    fn resize(&mut self, size: Size, scale: u32) {
        self.renderer.resize(size, scale);
    }

    fn render<'a>(
        &'a mut self,
        context: &PaintContext<'_>,
        background: Color,
        damage: Option<&[Rect]>,
        _: Option<&[crate::compositor::DamageRect]>,
    ) -> crate::Result<BackendFrame<'a>> {
        self.renderer.set_background_color(background);
        self.renderer.execute_with_damage(context, damage);
        *self.pixels.borrow_mut() = self.renderer.buffer().clone();
        Ok(BackendFrame::External)
    }
}

const SIZE: Size = Size {
    width: 300.0,
    height: 300.0,
};

fn captured(view: impl View + Clone, retained: bool) -> (RenderingPipeline, Rc<RefCell<Buffer>>) {
    let pixels = Rc::new(RefCell::new(Buffer::new(SIZE)));
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_paint_backend(Box::new(Capture {
        retained,
        renderer: CpuPaintRenderer::new(SIZE, 1000, Color::WHITE),
        pixels: pixels.clone(),
    }));
    let window = Window::new("Headers", view).decorated(false).size(SIZE);
    pipeline.set_root(window.create_element());
    pipeline.resize(SIZE);
    pipeline.layout_initial();
    pipeline.render_for_present().unwrap();
    (pipeline, pixels)
}

/// Whatever is kept between frames, each looks as if drawn from scratch.
fn assert_draws_like_new(view: impl View + Clone) {
    let (mut retained, pixels) = captured(view.clone(), true);
    let (mut direct, expected) = captured(view.clone(), false);
    let mut host = Host::new(view);
    for delta in [-4, -90, -100, -12, -13, -300, -1, 40, 260, -700, 3, 5_000] {
        for pipeline in [&mut retained, &mut direct, &mut host.pipeline] {
            wheel(pipeline, delta);
        }
        retained.render_for_present().unwrap();
        direct.render_for_present().unwrap();
        let expected = expected.borrow();
        assert!(pixels.borrow().data() == expected.data(), "after {delta}");
        let (buffer, _) = host.pipeline.render_with_damage().unwrap();
        assert!(buffer.data() == expected.data(), "layers after {delta}");
    }
}

#[test]
fn moving_headers_draw_as_if_from_scratch() {
    let items = state((0..100).collect());
    assert_draws_like_new(list(&items, &state(None)));
}

#[test]
fn glass_headers_show_the_rows_below() {
    let items = state((0..100).collect());
    let view = ListView::new(items, state(None), 20.0, |_, id: usize, _| {
        Rectangle::new().fill(color(id))
    })
    .section_headers(
        30.0,
        |id| *id / 10,
        |_| {
            Text::new("Header")
                .frame(f32::INFINITY, 30.0)
                .glass(crate::views::GlassMaterial::regular())
        },
    )
    .sticky_headers(true);
    let (mut pipeline, pixels) = captured(view.clone(), true);
    wheel(&mut pipeline, -100);
    pipeline.render_for_present().unwrap();
    let before = pixels.borrow().get_pixel(200, 15);
    wheel(&mut pipeline, -40);
    pipeline.render_for_present().unwrap();
    assert_ne!(pixels.borrow().get_pixel(200, 15), before);
    assert_draws_like_new(view);
}
