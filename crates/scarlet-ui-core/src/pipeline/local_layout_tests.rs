//! A layout of only what changed has to end like one of everything.
use super::*;
use crate::color::Color;
use crate::element::ComponentElement;
use crate::geometry::{Alignment, Size};
use crate::renderer::{BackendFrame, PaintBackend};
use crate::state::{State, generate_state_id};
use crate::view::{View, ViewExt};
use crate::views::{HStack, Rectangle, ScrollView, Spacer, Text, VStack, Window, ZStack};
use alloc::rc::Rc;
use core::cell::RefCell;

/// Keeps its pixels between frames and replaces only what is damaged.
struct Pixels(Rc<RefCell<crate::renderer::CpuPaintRenderer>>);

impl PaintBackend for Pixels {
    fn supports_retained_display_lists(&self) -> bool {
        true
    }
    fn resize(&mut self, _: Size, _: u32) {}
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
        match value % 9 {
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
    let cells: Vec<Cell> = (0..120)
        .map(|_| State::new(generate_state_id(), next(36)))
        .collect();
    let (mut pipeline, pixels) = mount(ZStack::new(vec![view(&cells)]));
    for step in 0..60 {
        for _ in 0..next(3) + 1 {
            cells[next(12) as usize].set(next(36));
        }
        pipeline.render_for_present().unwrap();
        let (fresh, expected) = mount(ZStack::new(vec![view(&cells)]));
        assert_eq!(places(&pipeline), places(&fresh), "{name}, step {step}");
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
