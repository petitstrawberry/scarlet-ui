//! A layout of only what changed has to end like one of everything.
use super::*;
use crate::color::Color;
use crate::element::{ComponentElement, LayoutConstraints};
use crate::geometry::{Alignment, Point, Size};
use crate::renderer::{BackendFrame, PaintBackend};
use crate::state::{State, generate_state_id};
use crate::view::{View, ViewExt};
use crate::views::{
    ContentMode, HStack, Layout, LayoutChildren, LayoutValueKey, LazyVStack, Rectangle, ScrollView,
    Select, Spacer, Surface, SurfaceRole, Text, VStack, Window, ZStack,
};
use alloc::rc::Rc;
use core::cell::RefCell;

/// Keeps its pixels between frames and replaces only what is damaged.
struct Pixels(Rc<RefCell<crate::renderer::CpuPaintRenderer>>);

impl PaintBackend for Pixels {
    fn supports_retained_display_lists(&self) -> bool {
        true
    }
    fn resize(&mut self, size: Size, scale: u32) {
        self.0.borrow_mut().resize(size, scale);
    }
    fn render<'a>(
        &'a mut self,
        context: &PaintContext<'_>,
        _: Color,
        damage: Option<&[Rect]>,
        _: Option<&[DamageRect]>,
    ) -> crate::error::Result<BackendFrame<'a>> {
        self.0.borrow_mut().execute_with_damage(context, damage);
        Ok(BackendFrame::External)
    }
}

const SIZE: Size = Size {
    width: 260.0,
    height: 220.0,
};

fn mount(view: impl View + Clone + 'static) -> (RenderingPipeline, Rc<RefCell<CpuPaintRenderer>>) {
    let pixels = Rc::new(RefCell::new(CpuPaintRenderer::new(
        SIZE,
        1000,
        Color::WHITE,
    )));
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_paint_backend(Box::new(Pixels(pixels.clone())));
    pipeline.set_root(
        Window::new("Test", view)
            .decorated(false)
            .size(SIZE)
            .background_color(Color::WHITE)
            .create_element(),
    );
    pipeline.resize(SIZE);
    pipeline.layout_initial();
    pipeline.render_for_present().unwrap();
    (pipeline, pixels)
}

fn places(pipeline: &RenderingPipeline) -> Vec<Rect> {
    fn walk(element: &dyn Element, places: &mut Vec<Rect>) {
        places.push(Rect::new(element.position(), element.bounds().size));
        for child in element.children() {
            walk(child.as_ref(), places);
        }
    }
    let mut places = Vec::new();
    walk(pipeline.element_tree().root().unwrap(), &mut places);
    places
}

/// What each element says of itself and of what is below it.
fn answers(pipeline: &RenderingPipeline) -> Vec<[bool; 5]> {
    fn walk(element: &dyn Element, answers: &mut Vec<[bool; 5]>) {
        answers.push([
            element.fill_width(),
            element.fill_height(),
            element.has_scroll_dependencies(),
            element.takes_viewport_hint(),
            element.holds_select(),
        ]);
        for child in element.children() {
            walk(child.as_ref(), answers);
        }
    }
    let mut answers = Vec::new();
    walk(pipeline.element_tree().root().unwrap(), &mut answers);
    answers
}

std::thread_local! {
    static QUIET: core::cell::Cell<bool> = const { core::cell::Cell::new(true) };
}

type Cell = State<u32>;

/// A view whose size, kind and wish for space depend on its state.
#[derive(Clone)]
struct Changing(Cell);

/// Keeps the state of a cell from the views around it, which otherwise describe
/// all of their children anew when it changes.
#[derive(Clone)]
struct Quiet {
    cell: Changing,
    quiet: bool,
}

impl View for Quiet {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            Box::new(view.cell.clone())
        }))
    }
    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        if self.quiet {
            Vec::new()
        } else {
            self.cell.listenables()
        }
    }
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

impl View for Changing {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), Self::body))
    }
    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        alloc::vec![&self.0]
    }
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

impl Changing {
    fn body(&self) -> Box<dyn View> {
        let value = self.0.get();
        let color = Color::rgb((value * 37 % 200) as u8, 90, (value * 71 % 200) as u8);
        let side = 6.0 + (value % 4) as f32 * 3.0;
        let kind = value
            .checked_sub(100)
            .map_or(value % 9, |rest| rest % 2 + 10);
        match kind {
            0 => Box::new(Text::new("a").font_size(10.0)) as Box<dyn View>,
            1 => Box::new(Text::new("wide label").font_size(10.0)),
            2 => Box::new(Rectangle::new().fill(color).frame(14.0, side)),
            3 => Box::new(Rectangle::new().fill(color).frame(side, 9.0)),
            4 => Box::new(Rectangle::new().fill(color).frame_height(9.0)),
            5 => Box::new(Spacer::new()),
            6 => Box::new(
                HStack::new((
                    Text::new("n").font_size(9.0),
                    Rectangle::new().fill(color).frame(side, side),
                ))
                .padding(2.0)
                .background(Color::rgb(230, 230, 200)),
            ),
            7 => Box::new(
                Rectangle::new()
                    .fill(color)
                    .frame(side, 9.0)
                    .offset(3.0, 1.0),
            ),
            // Follows what is visible, and wants all the width there is.
            10 => Box::new(LazyVStack::new(3, 5.0, move |_| {
                Rectangle::new().fill(color).frame(9.0, 4.0)
            })),
            11 => Box::new(Select::new(
                vec!["a".into()],
                crate::state::Binding::constant(0usize),
            )),
            _ => Box::new(Rectangle::new().fill(color).frame(side, 9.0).opacity(0.5)),
        }
    }
}

fn cell(state: &Cell) -> Quiet {
    Quiet {
        cell: Changing(state.clone()),
        quiet: QUIET.get(),
    }
}

fn row(cells: &[Cell]) -> HStack<(Quiet, Quiet, Quiet)> {
    HStack::new((cell(&cells[0]), cell(&cells[1]), cell(&cells[2]))).spacing(3.0)
}

fn check(name: &str, view: impl Fn(&[Cell]) -> Box<dyn View>) {
    let seeds = std::env::var("LAYOUT_SEEDS").map_or(3, |seeds| seeds.parse().unwrap());
    for seed in 0..seeds {
        check_with(name, seed, &view);
    }
}

fn check_with(name: &str, seed: u32, view: &impl Fn(&[Cell]) -> Box<dyn View>) {
    let name = alloc::format!("{name}, seed {seed}");
    QUIET.set(seed % 3 != 0);
    let mut seed = seed + 7;
    let mut next = move |limit: u32| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 16) % limit
    };
    // The last ones stand for views that are not among the usual ones.
    let kind = |value| if value < 36 { value } else { value + 64 };
    let cells: Vec<Cell> = (0..120)
        .map(|_| State::new(generate_state_id(), kind(next(40))))
        .collect();
    let (mut pipeline, pixels) = mount(ZStack::new(vec![view(&cells)]));
    for step in 0..60 {
        for _ in 0..next(3) + 1 {
            cells[next(12) as usize].set(kind(next(40)));
        }
        pipeline.render_for_present().unwrap();
        let (fresh, expected) = mount(ZStack::new(vec![view(&cells)]));
        assert_eq!(places(&pipeline), places(&fresh), "{name}, step {step}");
        assert_eq!(answers(&pipeline), answers(&fresh), "{name}, step {step}");
        assert_eq!(
            pipeline.scene_metadata.counts(),
            fresh.scene_metadata.counts(),
            "{name}, step {step}"
        );
        assert!(
            pixels.borrow().buffer().data() == expected.borrow().buffer().data(),
            "{name}, step {step}"
        );
    }
}

#[test]
fn changes_in_stacks_end_like_a_fresh_layout() {
    check("column", |cells| {
        Box::new(
            VStack::new((
                row(&cells[0..]),
                row(&cells[3..]),
                row(&cells[6..]),
                row(&cells[9..]),
            ))
            .spacing(2.0),
        )
    });
}

#[test]
fn changes_in_aligned_and_layered_stacks_end_like_a_fresh_layout() {
    check("layers", |cells| {
        let side = VStack::new((cell(&cells[0]), cell(&cells[1]), cell(&cells[2])))
            .alignment(Alignment::Leading);
        let layers = ZStack::new((cell(&cells[3]), row(&cells[4..]))).padding(4.0);
        Box::new(
            VStack::new((
                HStack::new((side, layers, cell(&cells[7]))),
                row(&cells[8..]).frame(120.0, 40.0),
            ))
            .alignment(Alignment::Trailing),
        )
    });
}

/// Next to a spacer, views that fill can be asked several times.
#[test]
fn changes_among_filling_views_and_spacers_end_like_a_fresh_layout() {
    check("fillers", |cells| {
        let limited = ScrollView::new(cell(&cells[0]))
            .vertical()
            .frame_width(40.0)
            .max_height(24.0);
        let filling = ScrollView::new(row(&cells[1..])).vertical();
        let line = HStack::new((
            cell(&cells[4]),
            ScrollView::new(cell(&cells[5])).horizontal(),
            Spacer::new(),
            ScrollView::new(cell(&cells[6]))
                .horizontal()
                .frame_height(20.0)
                .max_width(30.0),
            cell(&cells[7]),
        ))
        .frame_height(40.0);
        let column = (limited, cell(&cells[8]), filling, Spacer::new(), line);
        Box::new(VStack::new(column).spacing(2.0))
    });
}

/// What wraps a view answers for it, also where a change stays inside.
#[test]
fn changes_in_wrapped_views_end_like_a_fresh_layout() {
    check("wrapped", |cells| {
        let wrapped = |index: usize| {
            cell(&cells[index])
                .padding(1.0)
                .background(Color::rgb(210, 220, 230))
                .opacity(0.9)
        };
        let fixed = |index: usize| VStack::new((wrapped(index),)).frame(50.0, 30.0);
        Box::new(
            VStack::new((
                HStack::new((fixed(0), fixed(1), fixed(2))),
                HStack::new((fixed(3), fixed(4), fixed(5))),
                HStack::new((wrapped(6), wrapped(7))),
                wrapped(8),
            ))
            .spacing(2.0),
        )
    });
}

/// The ratio can follow from a size that is not the one offered at last.
#[test]
fn changes_in_views_with_a_ratio_end_like_a_fresh_layout() {
    check("ratio", |cells| {
        let stack = |index: usize| VStack::new((cell(&cells[index]), cell(&cells[index + 1])));
        let own = |index: usize, mode| cell(&cells[index]).aspect_ratio(None, mode);
        let view = VStack::new((
            HStack::new((
                own(0, ContentMode::Fit).frame(40.0, 30.0),
                own(1, ContentMode::Fill).frame(30.0, 30.0).clip(),
                stack(2).padding(1.0).aspect_ratio(None, ContentMode::Fit),
            ))
            .frame_height(40.0),
            stack(4)
                .opacity(0.9)
                .aspect_ratio(3.0, ContentMode::Fit)
                .frame_width(60.0),
            HStack::new((cell(&cells[6]), own(7, ContentMode::Fit))).frame_height(20.0),
            row(&cells[8..])
                .frame_height(20.0)
                .aspect_ratio(None, ContentMode::Fit),
            own(11, ContentMode::Fit),
        ))
        .spacing(2.0);
        Box::new(view)
    });
}

/// Lines of two columns, the first as wide as it needs to be. It can also
/// look at values and at stacks inside of the first.
#[derive(Clone, PartialEq)]
struct Columns {
    looks_inside: bool,
}

struct Indent;

impl LayoutValueKey for Indent {
    type Value = f32;

    fn default_value() -> f32 {
        0.0
    }
}

impl Layout for Columns {
    type Cache = f32;

    fn size(
        &self,
        proposal: LayoutConstraints,
        children: &mut LayoutChildren<'_>,
        first: &mut f32,
    ) -> Size {
        let offer = LayoutConstraints::loose(proposal.max_width.min(150.0), 60.0);
        for mut child in children.iter_mut().step_by(2) {
            *first = first.max(child.measure(offer).width);
        }
        let offer = LayoutConstraints::loose(150.0 - *first, 60.0);
        let (mut height, mut second) = (0.0, 0.0f32);
        for index in (0..children.len()).step_by(2) {
            let left = children.get(index).unwrap().size();
            let right = (children.get(index + 1)).map_or(Size::ZERO, |mut child| {
                child.measure(LayoutConstraints::loose(500.0, 60.0));
                child.measure(offer)
            });
            height += left.height.max(right.height);
            second = second.max(right.width);
        }
        Size::new(*first + second, height)
    }

    fn place(&self, _: Rect, children: &mut LayoutChildren<'_>, first: &mut f32) {
        let mut y = 0.0;
        for index in (0..children.len()).step_by(2) {
            let mut left = children.get(index).unwrap();
            let mut x = 0.0;
            if self.looks_inside {
                x = left.value::<Indent>();
                if let Some(stack) =
                    left.render_object::<crate::views::containers::HStackRenderObject>()
                {
                    x += crate::element::ElementRenderObject::size(stack).height;
                }
            }
            left.place(Point::new(x, y));
            let mut height = left.size().height;
            if let Some(mut right) = children.get(index + 1) {
                right.place(Point::new(*first, y));
                height = height.max(right.size().height);
            }
            y += height;
        }
    }

    fn is_same_as(&self, other: &Self) -> bool {
        self == other
    }
}

#[test]
fn changes_in_custom_layouts_end_like_a_fresh_layout() {
    for looks_inside in [false, true] {
        check("custom", move |cells| {
            let columns = Columns { looks_inside };
            let fixed =
                |index: usize| (row(&cells[index..]).frame(60.0, 20.0)).layout_value::<Indent>(3.0);
            let inner = columns.clone().children((
                VStack::new((cell(&cells[3]), cell(&cells[4]))).frame(30.0, 30.0),
                cell(&cells[5]).opacity(0.9),
                cell(&cells[6]),
            ));
            let content = (fixed(0), cell(&cells[7]), inner, cell(&cells[8]), fixed(9));
            Box::new(VStack::new((
                columns.children(content).frame(200.0, 150.0),
                cell(&cells[11]),
            )))
        });
    }
}

/// Which children there are, and what is given to their layout.
#[derive(Clone)]
struct Shape {
    order: Vec<u32>,
    shows: bool,
    indents: [f32; 5],
    looks_inside: bool,
    size: Size,
}

/// Children of custom layouts that come, go and change places.
#[derive(Clone)]
struct Shaped {
    shape: State<Shape>,
    cells: Vec<Cell>,
}

impl View for Shaped {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), Self::body))
    }
    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        alloc::vec![&self.shape]
    }
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

impl Shaped {
    fn body(&self) -> Box<dyn View> {
        let shape = self.shape.get();
        let columns = Columns {
            looks_inside: shape.looks_inside,
        };
        let mut views: Vec<Box<dyn View>> = Vec::new();
        for item in &shape.order {
            let index = *item as usize;
            let inner = HStack::new((cell(&self.cells[index]), cell(&self.cells[index + 5])));
            let indent = shape.indents[index];
            // This one has the size of its frame, whatever the stack in it has.
            let fixed = {
                let ground = Rectangle::new().fill(Color::rgb(210, 220, 230));
                ZStack::new((ground, inner.clone())).frame(40.0, 18.0)
            };
            views.push(match index {
                // Sometimes without a value.
                0 if indent == 0.0 => Box::new(fixed.key(*item)),
                0 | 1 => Box::new(fixed.layout_value::<Indent>(indent).padding(1.0).key(*item)),
                2 => Box::new(
                    (columns.clone())
                        .children((inner.layout_value::<Indent>(indent), cell(&self.cells[10])))
                        .layout_value::<Indent>(indent)
                        .key(*item),
                ),
                _ => Box::new(inner.layout_value::<Indent>(indent).key(*item)),
            });
        }
        let last = cell(&self.cells[11]).transition(crate::animation::Transition::opacity());
        views.insert(views.len() / 2, Box::new(shape.shows.then_some(last)));
        let content = columns.children(views);
        let Size { width, height } = shape.size;
        Box::new(VStack::new((
            content.frame(width, height),
            Text::new("below").font_size(9.0),
        )))
    }
}

/// Like `places`, without empty optional views, which keep their last place.
fn shown(pipeline: &RenderingPipeline) -> Vec<Rect> {
    fn walk(element: &dyn Element, places: &mut Vec<Rect>) {
        if element.occupies_layout() {
            places.push(element.bounds());
            (element.children().iter()).for_each(|child| walk(child.as_ref(), places));
        }
    }
    let mut places = Vec::new();
    walk(pipeline.element_tree().root().unwrap(), &mut places);
    places
}

/// The places of what is hit at some points, from the outside in.
fn hits(pipeline: &RenderingPipeline) -> Vec<Vec<Rect>> {
    let tree = pipeline.element_tree();
    let mut hits = Vec::new();
    for index in 0..60 {
        let point = Point::new((index % 10) as f32 * 26.0, (index / 10) as f32 * 30.0 + 3.0);
        let path = crate::event::EventDispatcher::new().hit_test_with_path_ids(tree, point);
        let path = path.unwrap_or_default().into_iter();
        hits.push(
            path.map(|id| tree.find_element(id).unwrap().bounds())
                .collect(),
        );
    }
    hits
}

#[test]
fn children_that_come_go_and_move_in_custom_layouts_end_like_a_fresh_layout() {
    use crate::animation::{Animation, with_animation};
    use core::time::Duration;

    let seeds = std::env::var("LAYOUT_SEEDS").map_or(3, |seeds| seeds.parse().unwrap());
    for first in 0..seeds {
        QUIET.set(first % 3 != 0);
        let mut seed: u32 = first + 77;
        let mut next = move |limit: u32| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) % limit
        };
        let cells = (0..12).map(|_| State::new(generate_state_id(), next(36)));
        let view = Shaped {
            cells: cells.collect(),
            shape: State::new(
                generate_state_id(),
                Shape {
                    order: vec![0, 1, 2, 3, 4],
                    shows: true,
                    indents: [2.0; 5],
                    looks_inside: true,
                    size: Size::new(200.0, 150.0),
                },
            ),
        };
        let (mut pipeline, pixels) = mount(view.clone());
        for step in 0..60 {
            for _ in 0..next(3) {
                view.cells[next(12) as usize].set(next(36));
            }
            let mut shape = view.shape.get();
            match next(9) {
                0 => {
                    let from = next(shape.order.len() as u32) as usize;
                    let item = shape.order.remove(from);
                    let to = next(shape.order.len() as u32 + 1) as usize;
                    shape.order.insert(to, item);
                }
                1 if shape.order.len() > 1 => {
                    shape.order.pop();
                }
                2 => {
                    let missing = (0..5).find(|item| !shape.order.contains(item));
                    shape.order.extend(missing);
                }
                3 => shape.shows = !shape.shows,
                4 => shape.indents[next(5) as usize] = next(4) as f32 * 5.0,
                5 => shape.looks_inside = !shape.looks_inside,
                6 => shape.size.width = 100.0 + next(5) as f32 * 30.0,
                _ => {}
            }
            let animation = Animation::linear(Duration::from_millis(60));
            match next(3) {
                0 => with_animation(animation, || view.shape.set(shape)),
                1 => view.shape.set(shape),
                _ => {}
            }
            pipeline.render_for_present().unwrap();
            if next(2) == 0 {
                // Go on changing while something may still move.
                pipeline.advance_visual_animations(Duration::from_millis(20));
                pipeline.render_for_present().unwrap();
                continue;
            }
            for _ in 0..8 {
                pipeline.advance_visual_animations(Duration::from_millis(20));
                pipeline.render_for_present().unwrap();
            }
            assert!(!pipeline.has_visual_animation());
            let (fresh, expected) = mount(view.clone());
            let name = alloc::format!("seed {first}, step {step}");
            assert_eq!(shown(&pipeline), shown(&fresh), "{name}");
            assert_eq!(answers(&pipeline), answers(&fresh), "{name}");
            assert_eq!(hits(&pipeline), hits(&fresh), "{name}");
            let counts = pipeline.scene_metadata.counts();
            assert_eq!(counts, fresh.scene_metadata.counts(), "{name}");
            assert!(
                pixels.borrow().buffer().data() == expected.borrow().buffer().data(),
                "{name}"
            );
        }
    }
}

#[test]
fn changes_in_a_long_scrolled_list_end_like_a_fresh_layout() {
    check("list", |cells| {
        let rows: Vec<_> = (0..40).map(|index| row(&cells[index * 3..])).collect();
        Box::new(ScrollView::new(VStack::new(rows).spacing(2.0)).vertical())
    });
}

/// How many rows are laid out for one that changes.
#[test]
fn a_change_in_a_list_leaves_the_other_rows_alone() {
    let cells: Vec<Cell> = (0..400)
        .map(|_| State::new(generate_state_id(), 29))
        .collect();
    let rows = VStack::new(cells.iter().map(cell).collect::<Vec<_>>());
    let (mut pipeline, _) = mount(ScrollView::new(rows).vertical());
    let count = places(&pipeline).len();
    assert!(count > 1200);
    // The first frame after mounting still looks at everything.
    pipeline.render_for_present().unwrap();
    cells[200].set(65);
    pipeline.render_for_present().unwrap();
    // Another color, and then another width that is not the largest.
    for value in [29, 12] {
        pipeline.scene_metadata.visits = 0;
        pipeline.retained_paint.sync_visits = 0;
        cells[200].set(value);
        pipeline.render_for_present().unwrap();
        assert!(!pipeline.pipeline_owner.last_geometry_changed());
        let visits = (
            pipeline.scene_metadata.visits,
            pipeline.retained_paint.sync_visits,
        );
        assert!(visits.0 < 40 && visits.1 < 40, "{visits:?} of {count}");
    }
}

/// A list whose rows follow a state, each with a view of its own.
#[derive(Clone)]
struct Ordered {
    order: State<Vec<usize>>,
    cells: Vec<Cell>,
    /// A scrolled list stays at the row that it showed first. One of a given
    /// size offers its rows another height whenever their number changes.
    scrolls: Option<bool>,
}

#[derive(Clone)]
struct Line {
    key: crate::view::ViewKey,
    cell: Cell,
}

impl View for Line {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |line| {
            let content = Changing(line.cell.clone())
                .padding(1.0)
                .alignment(Alignment::Leading)
                .frame_height(14.0);
            Box::new(Surface::new(content, SurfaceRole::Structural).fill(Color::WHITE))
        }))
    }
    fn key(&self) -> Option<&crate::view::ViewKey> {
        Some(&self.key)
    }
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

impl View for Ordered {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            let lines: Vec<_> = (view.order.get().iter())
                .map(|&index| Line {
                    key: index.into(),
                    cell: view.cells[index].clone(),
                })
                .collect();
            let lines = VStack::new(lines).alignment(Alignment::Leading);
            let height = view.order.get().len() as f32 * 14.0;
            if let Some(sized) = view.scrolls {
                // Its bars also show that the wheel was used without any effect.
                let scroll = ScrollView::new(lines)
                    .vertical()
                    .scrollbar_visibility(crate::views::ScrollbarVisibility::Never);
                Box::new(if sized {
                    scroll.content_size(0.0, height)
                } else {
                    scroll
                }) as Box<dyn View>
            } else {
                Box::new(lines)
            }
        }))
    }
    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        vec![&self.order]
    }
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

fn cells(count: usize) -> Vec<Cell> {
    (0..count)
        .map(|index| State::new(generate_state_id(), index as u32 % 36))
        .collect()
}

#[test]
fn rows_in_another_order_end_like_a_fresh_layout() {
    let list = Ordered {
        order: State::new(generate_state_id(), (0..30).collect()),
        cells: cells(60),
        scrolls: None,
    };
    let (mut pipeline, pixels) = mount(list.clone());
    let mut seed = 5u32;
    let mut next = |limit: usize| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 16) as usize % limit
    };
    for step in 0..200 {
        for _ in 0..next(3) {
            list.cells[next(60)].set(next(36) as u32);
        }
        list.order.update(|order| {
            for _ in 0..next(3) {
                let row = next(60);
                let old = order.iter().position(|other| *other == row);
                if let Some(old) = old {
                    order.remove(old);
                }
                // Rows that were there move, or leave.
                if old.is_none() || next(2) == 0 {
                    order.insert(next(order.len().min(12) + 1), row);
                }
            }
        });
        if next(8) == 0 {
            pipeline.resize(SIZE);
        }
        pipeline.render_for_present().unwrap();
        let (fresh, expected) = mount(list.clone());
        assert_eq!(places(&pipeline), places(&fresh), "step {step}");
        assert!(
            pixels.borrow().buffer().data() == expected.borrow().buffer().data(),
            "step {step}"
        );
    }
}

/// Rows that enter, leave or move do not make the others lay out or paint.
#[test]
fn rows_that_only_move_are_passed_over() {
    for sized in [false, true] {
        let order = State::new(generate_state_id(), (0..399).collect::<Vec<_>>());
        let (mut pipeline, _) = mount(Ordered {
            order: order.clone(),
            cells: cells(400),
            scrolls: Some(sized),
        });
        let count = places(&pipeline).len();
        pipeline.render_for_present().unwrap();
        order.update(|order| order.insert(0, 399));
        pipeline.render_for_present().unwrap();
        for insert in [false, true] {
            pipeline.scene_metadata.visits = 0;
            pipeline.retained_paint.sync_visits = 0;
            order.update(|order| {
                if insert {
                    order.insert(0, 399)
                } else {
                    order.remove(0);
                }
            });
            pipeline.render_for_present().unwrap();
            let visits = (
                pipeline.scene_metadata.visits,
                pipeline.retained_paint.sync_visits,
            );
            assert!(visits.0 < 450 && visits.1 < 450, "{visits:?} of {count}");
        }
    }
}

/// A view that offers what a state says to rows of a fixed and of any height.
#[derive(Clone)]
struct Offered {
    space: State<(f32, f32)>,
    cells: Vec<Cell>,
}

impl View for Offered {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            let (width, height) = view.space.get();
            let cell = |index: usize| cell(&view.cells[index]);
            let fixed = |index| {
                cell(index)
                    .alignment(Alignment::Trailing)
                    .frame_height(22.0)
                    .on_click(|| {})
                    .background(Color::rgb(210, 220, 230))
            };
            let wide = cell(2)
                .padding(2.0)
                .frame_width(60.0)
                .border(Color::BLACK, 1.0);
            let exact = cell(3).frame(40.0, 18.0).clip_radius(4.0).opacity(0.8);
            Box::new(
                VStack::new((fixed(0), fixed(1), wide, exact, cell(4)))
                    .alignment(Alignment::Leading)
                    .frame(width, height),
            )
        }))
    }
    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        vec![&self.space]
    }
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

/// A layout that is kept for another offer is the one that offer leads to.
#[test]
fn other_offers_end_like_a_fresh_layout() {
    let view = Offered {
        space: State::new(generate_state_id(), (200.0, 200.0)),
        cells: cells(5),
    };
    let (mut pipeline, pixels) = mount(view.clone());
    let mut seed = 11u32;
    let mut next = |limit: usize| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 16) as usize % limit
    };
    for step in 0..400 {
        if next(3) > 0 {
            // Down to less than a row needs.
            let space = (next(12) as f32 * 20.0, next(12) as f32 * 18.0);
            view.space.set(space);
        }
        if next(3) == 0 {
            view.cells[next(5)].set(next(36) as u32);
        }
        pipeline.render_for_present().unwrap();
        let (fresh, expected) = mount(view.clone());
        assert_eq!(places(&pipeline), places(&fresh), "step {step}");
        assert!(
            pixels.borrow().buffer().data() == expected.borrow().buffer().data(),
            "step {step}"
        );
    }
}

fn wheel(pipeline: &mut RenderingPipeline, delta_y: f32) {
    pipeline.handle_event(&crate::event::Event::Mouse(
        crate::event::MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y,
            x: 60.0,
            y: 60.0,
            phase: crate::event::WheelPhase::Moved,
            source: crate::event::ScrollSource::Trackpad,
        },
    ));
}

/// What waits while a window changes its size is there once it shows.
#[test]
fn other_window_sizes_end_like_a_fresh_recording() {
    for first in 0..6u32 {
        let list = Ordered {
            order: State::new(generate_state_id(), (0..80).collect()),
            cells: cells(120),
            scrolls: Some(first % 2 == 0),
        };
        let side = Rectangle::new()
            .fill(Color::rgb(90, 90, 160))
            .frame_width(30.0);
        let (mut pipeline, pixels) = mount(HStack::new((side, list.clone())));
        let mut seed = first + 3;
        let mut next = |limit: usize| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as usize % limit
        };
        let mut postponed = 0;
        for step in 0..150 {
            // Several at once, as events arrive between frames.
            for _ in 0..next(2) + 1 {
                match next(6) {
                    0..3 => {
                        let size = (140 + next(9) * 20, 100 + next(9) * 20);
                        pipeline.resize(Size::new(size.0 as f32, size.1 as f32));
                    }
                    3 => list.cells[next(120)].set(next(36) as u32),
                    4 => wheel(&mut pipeline, next(400) as f32 - 200.0),
                    _ => list.order.update(|order| {
                        let row = order.remove(next(order.len()));
                        order.insert(next(order.len()), row);
                    }),
                }
            }
            pipeline.render_for_present().unwrap();
            postponed += usize::from(pipeline.retained_paint.has_deferred_paint());
            if next(3) > 0 {
                continue;
            }
            let shown = pixels.borrow().buffer().data().to_vec();
            let waiting = core::mem::take(&mut pipeline.retained_paint);
            let needs_full = core::mem::replace(&mut pipeline.paint_needs_full, true);
            pipeline.render_for_present().unwrap();
            assert!(
                shown == pixels.borrow().buffer().data(),
                "seed {first}, step {step}"
            );
            // Go on with the older recordings.
            pipeline.retained_paint = waiting;
            pipeline.paint_needs_full = needs_full;
        }
        assert!(postponed > 10, "{postponed}");
    }
}

/// A window of another size only records the rows that it shows again.
#[test]
fn rows_out_of_sight_wait_while_a_window_changes_its_size() {
    let order = State::new(generate_state_id(), (0..400).collect::<Vec<_>>());
    let (mut pipeline, _) = mount(Ordered {
        order,
        cells: cells(400),
        scrolls: Some(false),
    });
    let count = places(&pipeline).len();
    for width in [250.0, 240.0] {
        pipeline.retained_paint.sync_visits = 0;
        pipeline.resize(Size::new(width, SIZE.height));
        pipeline.render_for_present().unwrap();
        let visits = pipeline.retained_paint.sync_visits;
        assert!(visits < 520, "{visits} of {count}");
        assert!(pipeline.retained_paint.has_deferred_paint());
    }
    wheel(&mut pipeline, -40.0);
    pipeline.render_for_present().unwrap();
    assert!(!pipeline.retained_paint.has_deferred_paint());
}
