use super::*;
use crate::animation::{Animation, Transition, with_animation};
use crate::color::Color;
use crate::compositor::DamageRect;
use crate::element::{ComponentElement, ElementId};
use crate::event::EventDispatcher;
use crate::pipeline::RenderingPipeline;
use crate::renderer::{BackendFrame, CpuPaintRenderer, PaintBackend, PaintContext};
use crate::state::{Listenable, State, generate_state_id};
use crate::view::ViewExt;
use crate::views::{Drawing, Rectangle, VStack, Window, ZStack};
use alloc::rc::Rc;
use core::cell::RefCell;
use core::time::Duration;

const SIZE: Size = Size {
    width: 200.0,
    height: 120.0,
};

type Count = Rc<Cell<usize>>;

fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

/// A layout made of closures, which counts how often it runs.
#[derive(Clone)]
struct Closures {
    runs: Count,
    size: Rc<dyn Fn(LayoutConstraints, &mut LayoutChildren<'_>) -> Size>,
    place: Rc<dyn Fn(Rect, &mut LayoutChildren<'_>)>,
    fills: bool,
    same: bool,
}

fn layout(
    size: impl Fn(LayoutConstraints, &mut LayoutChildren<'_>) -> Size + 'static,
    place: impl Fn(Rect, &mut LayoutChildren<'_>) + 'static,
) -> Closures {
    Closures {
        runs: Count::default(),
        size: Rc::new(size),
        place: Rc::new(place),
        fills: false,
        same: false,
    }
}

impl Layout for Closures {
    type Cache = ();

    fn size(
        &self,
        proposal: LayoutConstraints,
        children: &mut LayoutChildren<'_>,
        _: &mut (),
    ) -> Size {
        self.runs.set(self.runs.get() + 1);
        (self.size)(proposal, children)
    }

    fn place(&self, bounds: Rect, children: &mut LayoutChildren<'_>, _: &mut ()) {
        (self.place)(bounds, children);
    }

    fn fills(&self) -> (bool, bool) {
        (self.fills, self.fills)
    }

    fn is_same_as(&self, _: &Self) -> bool {
        self.same
    }
}

/// Puts the children below each other.
fn column(proposal: LayoutConstraints, children: &mut LayoutChildren<'_>) -> Size {
    let offer = LayoutConstraints::loose(proposal.max_width, f32::INFINITY);
    children.iter_mut().fold(Size::ZERO, |total, mut child| {
        let size = child.measure(offer);
        Size::new(total.width.max(size.width), total.height + size.height)
    })
}

fn place_column(_: Rect, children: &mut LayoutChildren<'_>) {
    let mut y = 0.0;
    for mut child in children.iter_mut() {
        child.place(Point::new(0.0, y));
        y += child.size().height;
    }
}

/// Has a size from a state and counts its layouts.
#[derive(Clone)]
struct Leaf {
    layouts: Count,
    size: State<Size>,
}

impl Leaf {
    fn new(width: f32, height: f32) -> Self {
        Self {
            layouts: Count::default(),
            size: state(Size::new(width, height)),
        }
    }
}

impl View for Leaf {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_child_views(
            self.clone(),
            |leaf| LeafObject {
                layouts: leaf.layouts.clone(),
                wish: leaf.size.get(),
                size: Size::ZERO,
            },
            Some(|object: &mut LeafObject, leaf: &Self| {
                if core::mem::replace(&mut object.wish, leaf.size.get()) == object.wish {
                    UpdateResult::NoChange
                } else {
                    UpdateResult::Updated
                }
            }),
            ChildViews::Built(|_| Vec::new()),
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.size]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct LeafObject {
    layouts: Count,
    wish: Size,
    size: Size,
}

impl ElementRenderObject for LeafObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn update_needs_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.layouts.set(self.layouts.get() + 1);
        self.size = constraints.constrain(self.wish);
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// A part of the tree that is described from a state.
#[derive(Clone)]
struct Described<T: Clone + 'static> {
    state: State<T>,
    body: Rc<dyn Fn(T) -> Box<dyn View>>,
}

fn described<T: Clone + 'static, V: View>(
    state: &State<T>,
    body: impl Fn(T) -> V + 'static,
) -> Described<T> {
    Described {
        state: state.clone(),
        body: Rc::new(move |value| Box::new(body(value))),
    }
}

impl<T: Clone + 'static> View for Described<T> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            (view.body)(view.state.get())
        }))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.state]
    }
}

/// Keeps its pixels between frames and replaces only what is damaged.
struct Pixels(Rc<RefCell<CpuPaintRenderer>>);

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

struct Host {
    pipeline: RenderingPipeline,
    pixels: Rc<RefCell<CpuPaintRenderer>>,
}

impl Host {
    /// Show a view at the upper left corner of a window.
    fn new(content: impl View + Clone + 'static) -> Self {
        let renderer = CpuPaintRenderer::new(SIZE, 1000, Color::WHITE);
        let pixels = Rc::new(RefCell::new(renderer));
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_paint_backend(Box::new(Pixels(pixels.clone())));
        let content = content.alignment(crate::geometry::Alignment::TopLeading);
        let window = Window::new("Test", content).decorated(false);
        let window = window.size(SIZE).background_color(Color::WHITE);
        pipeline.set_root(window.create_element());
        pipeline.resize(SIZE);
        pipeline.layout_initial();
        let mut host = Self { pipeline, pixels };
        host.frame();
        // The first frame after mounting still looks at everything.
        host.frame();
        host
    }

    fn frame(&mut self) -> Vec<u32> {
        self.pipeline.render_for_present().unwrap();
        self.pixels.borrow().buffer().as_slice().to_vec()
    }

    /// Show a frame and count what it laid out.
    fn count<const N: usize>(&mut self, counts: [&Count; N]) -> [usize; N] {
        let before = counts.map(|count| count.get());
        self.frame();
        let after = counts.map(|count| count.get());
        self.frame();
        assert_eq!(counts.map(|count| count.get()), after, "work while idle");
        core::array::from_fn(|index| after[index] - before[index])
    }

    fn tick(&mut self, milliseconds: u64) {
        self.pipeline
            .advance_visual_animations(Duration::from_millis(milliseconds));
        self.frame();
    }

    /// The outermost element with a layout of closures.
    fn layout(&self) -> &dyn Element {
        find_layout(self.pipeline.element_tree().root().unwrap()).unwrap()
    }

    fn places(&self) -> Vec<Point> {
        let children = self.layout().children().iter();
        children.map(|child| child.position()).collect()
    }
}

fn find_layout(element: &dyn Element) -> Option<&dyn Element> {
    if (element.render_object())
        .is_some_and(|object| object.as_any().is::<LayoutRenderObject<Closures>>())
    {
        return Some(element);
    }
    let mut children = element.children().iter();
    children.find_map(|child| find_layout(child.as_ref()))
}

fn loose(side: f32) -> LayoutConstraints {
    LayoutConstraints::loose(side, side)
}

#[test]
fn a_known_offer_is_not_laid_out_again_and_the_last_one_is_kept() {
    let leaf = Leaf::new(50.0, 50.0);
    let once = layout(
        |_, children| {
            let mut child = children.get(0).unwrap();
            assert_eq!(child.size(), Size::ZERO);
            child.measure(loose(30.0));
            child.measure(loose(30.0));
            assert_eq!(child.size(), Size::new(30.0, 30.0));
            child.size()
        },
        |bounds, children| {
            assert_eq!(bounds, Rect::from_xywh(0.0, 0.0, 30.0, 30.0));
            let mut child = children.get(0).unwrap();
            child.measure(loose(30.0));
            child.place(Point::new(4.0, 5.0));
            assert!(children.get(1).is_none());
        },
    );
    let mut element = once.children((leaf.clone(),)).create_element();
    element.layout(loose(100.0));
    assert_eq!(leaf.layouts.get(), 1);
    assert_eq!(
        element.children()[0].bounds(),
        Rect::from_xywh(4.0, 5.0, 30.0, 30.0)
    );

    let several = layout(
        |_, children| {
            let mut child = children.get(0).unwrap();
            child.measure(loose(30.0));
            child.measure(loose(20.0));
            // This looks at the layout for the last offer, too.
            child.measure(loose(30.0));
            let object = child.render_object::<LeafObject>().unwrap();
            assert_eq!(object.size, Size::new(30.0, 30.0));
            child.measure(loose(20.0));
            Size::new(60.0, 60.0)
        },
        |_, children| {
            let mut child = children.get(0).unwrap();
            // Placed first and measured then.
            child.place(Point::ZERO);
            assert_eq!(child.measure(loose(30.0)), Size::new(30.0, 30.0));
        },
    );
    leaf.layouts.set(0);
    let mut element = several.children((leaf.clone(),)).create_element();
    element.layout(loose(100.0));
    assert_eq!(leaf.layouts.get(), 3);
    assert_eq!(
        element.children()[0].bounds().size,
        Size::new(30.0, 30.0),
        "laid out with the offer it is placed with"
    );

    // More offers than are kept.
    let many = layout(
        |_, children| {
            let mut child = children.get(0).unwrap();
            for side in [10.0, 20.0, 30.0, 40.0, 50.0, 10.0] {
                assert_eq!(child.measure(loose(side)), Size::new(side, side));
            }
            Size::ZERO
        },
        |_, _| {},
    );
    leaf.layouts.set(0);
    let mut element = many.children((leaf.clone(),)).create_element();
    element.layout(loose(100.0));
    assert_eq!(leaf.layouts.get(), 6);
    assert_eq!(element.children()[0].bounds().size, Size::new(10.0, 10.0));
}

#[test]
fn children_that_are_forgotten_are_centered() {
    let sizes = [(20.0, 10.0), (300.0, 10.0)].map(|(width, height)| Leaf::new(width, height));
    let forgetful = layout(
        |_, children| {
            children.get(0).unwrap().measure(loose(16.0));
            Size::new(100.0, 40.0)
        },
        |_, _| {},
    );
    let mut element = forgetful
        .children(sizes.into_iter().collect::<Vec<_>>())
        .create_element();
    element.layout(loose(200.0));
    let bounds: Vec<_> = (element.children().iter())
        .map(|child| child.bounds())
        .collect();
    assert_eq!(
        bounds,
        [
            Rect::from_xywh(42.0, 15.0, 16.0, 10.0),
            // Offered the size of the layout.
            Rect::from_xywh(0.0, 15.0, 100.0, 10.0),
        ]
    );
}

#[test]
fn unusual_offers_and_answers_do_no_harm() {
    let nan = f32::NAN;
    let (wide, tight) = (f32::INFINITY, LayoutConstraints::tight(30.0, 20.0));
    for (offer, answer, expected) in [
        (loose(wide), (wide, wide), (0.0, 0.0)),
        (loose(wide), (12.0, 13.0), (12.0, 13.0)),
        (loose(wide), (nan, 13.0), (0.0, 13.0)),
        (loose(50.0), (-4.0, 90.0), (0.0, 50.0)),
        (loose(50.0), (wide, -wide), (50.0, 0.0)),
        (LayoutConstraints::tight(wide, 9.0), (4.0, 4.0), (4.0, 9.0)),
        (tight, (nan, 90.0), (30.0, 20.0)),
        // A minimum above the maximum, and numbers that no size has.
        (
            LayoutConstraints::new(40.0, 10.0, nan, nan),
            (12.0, 13.0),
            (40.0, 0.0),
        ),
        (
            LayoutConstraints::new(-9.0, -5.0, 3.0, wide),
            (12.0, wide),
            (0.0, 3.0),
        ),
    ] {
        let odd = layout(
            move |proposal, children| {
                assert!(proposal.min_width <= proposal.max_width);
                assert!(proposal.min_height <= proposal.max_height);
                let mut child = children.get(0).unwrap();
                child.measure(LayoutConstraints::new(9.0, 2.0, nan, -1.0));
                assert_eq!(child.size(), Size::new(9.0, 0.0));
                // It cannot be infinite.
                child.measure(LayoutConstraints::tight(wide, wide));
                assert_eq!(child.size(), Size::new(5.0, 5.0));
                Size::new(answer.0, answer.1)
            },
            move |_, children| {
                let mut child = children.get(0).unwrap();
                child.place_in(Rect::from_xywh(nan, 3.0, nan, 5.0));
            },
        );
        let mut element = odd.children((Leaf::new(5.0, 5.0),)).create_element();
        let size = element.layout(offer);
        assert_eq!(size, Size::new(expected.0, expected.1), "{offer:?}");
        assert_eq!(element.bounds().size, size);
        assert_eq!(
            element.children()[0].bounds(),
            Rect::from_xywh(0.0, 3.0, 0.0, 5.0)
        );
    }
    let mut empty = layout(|_, _| Size::new(7.0, 8.0), |_, _| {})
        .children(())
        .create_element();
    assert_eq!(empty.layout(loose(50.0)), Size::new(7.0, 8.0));
}

#[test]
fn moved_children_glide_and_removed_ones_leave() {
    let seen = Rc::new(Cell::new(0));
    let order = state(alloc::vec![1u64, 2, 3]);
    let shows = state(true);
    let counted = seen.clone();
    let stacked = layout(
        move |proposal, children| {
            counted.set(children.len());
            assert_eq!(children.iter_mut().count(), children.len());
            column(proposal, children)
        },
        place_column,
    );
    let content = {
        let (order, shows, stacked) = (order.clone(), shows.clone(), stacked);
        described(&order, move |keys| {
            let stacked = stacked.clone();
            described(&shows, move |shows| {
                let mut views: Vec<Box<dyn View>> = (keys.iter())
                    .map(|key| Box::new(Rectangle::new().frame(20.0, 10.0).key(*key)) as _)
                    .collect();
                let last = Rectangle::new().frame(20.0, 10.0);
                views.push(Box::new(
                    shows.then(|| last.transition(Transition::opacity())),
                ));
                stacked.clone().children(views)
            })
        })
    };
    let mut host = Host::new(content);
    let ids = |host: &Host| -> Vec<ElementId> {
        let children = host.layout().children().iter();
        children.map(|child| child.id()).collect()
    };
    let before = ids(&host);
    assert_eq!(seen.get(), 4);
    let y = |host: &Host| -> Vec<f32> { host.places().iter().map(|place| place.y).collect() };
    assert_eq!(y(&host), [0.0, 10.0, 20.0, 30.0]);

    let animation = Animation::linear(Duration::from_millis(100));
    with_animation(animation, || order.set(alloc::vec![3, 2, 1]));
    host.frame();
    let after = ids(&host);
    assert_eq!(after, [before[2], before[1], before[0], before[3]]);
    assert_eq!(y(&host), [20.0, 10.0, 0.0, 30.0]);
    host.tick(50);
    assert_eq!(y(&host), [10.0, 10.0, 10.0, 30.0]);
    host.tick(50);
    assert_eq!(y(&host), [0.0, 10.0, 20.0, 30.0]);

    with_animation(animation, || shows.set(false));
    host.frame();
    assert_eq!(seen.get(), 3, "a leaving child is not arranged");
    assert_eq!(host.layout().children().len(), 4);
    assert_eq!(host.layout().bounds().size.height, 30.0);
    host.tick(50);
    assert_eq!(y(&host), [0.0, 10.0, 20.0, 30.0]);
    host.tick(60);
    host.frame();
    assert!(!host.pipeline.has_visual_animation());
}

#[test]
fn a_child_that_keeps_its_size_leaves_the_others_alone() {
    let leaf = Leaf::new(30.0, 10.0);
    let others = [Leaf::new(5.0, 5.0), Leaf::new(6.0, 6.0)];
    let stacked = layout(column, |bounds, children| {
        // A second offer.
        let mut first = children.get(0).unwrap();
        first.measure(LayoutConstraints::loose(bounds.size.width, 10.0));
        place_column(bounds, children);
    });
    let runs = stacked.runs.clone();
    let views = (
        leaf.clone().frame(40.0, 20.0),
        others[0].clone(),
        others[1].clone().padding(1.0),
    );
    let mut host = Host::new(stacked.children(views));
    let counts = [&runs, &others[0].layouts, &others[1].layouts];
    leaf.size.set(Size::new(20.0, 12.0));
    assert_eq!(host.count(counts), [0, 0, 0]);
    // One that has another size has the layout run, and not the others.
    others[0].size.set(Size::new(5.0, 9.0));
    let [layouts, changed, other] = host.count(counts);
    assert_eq!((layouts, other), (1, 0));
    assert!(changed > 0);
    assert_eq!(host.places()[2], Point::new(0.0, 29.0));
}

/// Puts the second child at the width that the leaf in the first one has.
fn follow(leaf: usize) -> Closures {
    layout(
        |_, children| {
            let mut second = children.get(1).unwrap();
            second.measure(loose(100.0));
            Size::new(80.0, 40.0)
        },
        move |_, children| {
            let mut first = children.get(0).unwrap();
            first.place_in(Rect::from_xywh(0.0, 0.0, 60.0, 40.0));
            assert!(
                first
                    .render_object::<crate::views::TextRenderObject>()
                    .is_none()
            );
            let found = first.render_object::<LeafObject>().unwrap();
            let x = found.size.width + leaf as f32;
            children.get(1).unwrap().place(Point::new(x, 0.0));
        },
    )
}

#[test]
fn a_layout_that_looks_inside_runs_after_each_layout_below() {
    let (leaf, second) = (Leaf::new(30.0, 10.0), Leaf::new(5.0, 5.0));
    let other = Leaf::new(8.0, 8.0);
    let watching = follow(0);
    let runs = watching.runs.clone();
    let inside = VStack::new((leaf.clone(), second.clone())).frame(50.0, 30.0);
    let mut host = Host::new(watching.children((inside.clone(), other.clone())));
    assert_eq!(host.places()[1].x, 30.0);
    let counts = [&runs, &other.layouts];
    leaf.size.set(Size::new(20.0, 10.0));
    assert_eq!(host.count(counts), [1, 0]);
    assert_eq!(host.places()[1].x, 20.0);
    // Two changes in one frame.
    leaf.size.set(Size::new(25.0, 10.0));
    second.size.set(Size::new(6.0, 6.0));
    assert_eq!(host.count(counts), [1, 0]);
    assert_eq!(host.places()[1].x, 25.0);

    // One within another.
    let (inner, outer) = (follow(1), follow(2));
    let runs = [inner.runs.clone(), outer.runs.clone()];
    let views = (inner.children((inside, other.clone())), other.clone());
    let mut host = Host::new(outer.children(views));
    let counts = [&runs[0], &runs[1], &other.layouts];
    leaf.size.set(Size::new(20.0, 10.0));
    assert_eq!(host.count(counts), [1, 1, 0]);
    assert_eq!(host.places()[1].x, 22.0);
    let inner = find_layout(host.layout().children()[0].as_ref()).unwrap();
    assert_eq!(inner.children()[1].position().x, 21.0);
}

#[test]
fn a_refreshed_child_is_drawn_again_in_the_same_frame() {
    for refreshes in [true, false] {
        let leaf = Leaf::new(10.0, 10.0);
        let color = Rc::new(Cell::new(Color::RED));
        let shown = color.clone();
        let drawing = Drawing::new(move |ctx, size| {
            ctx.fill_rect(Rect::new(Point::ZERO, size), shown.get());
        });
        let coloring = layout(
            |_, _| Size::new(60.0, 40.0),
            move |_, children| {
                let mut first = children.get(0).unwrap();
                first.place_in(Rect::from_xywh(0.0, 0.0, 20.0, 20.0));
                let width = first.render_object::<LeafObject>().unwrap().size.width;
                color.set(if width > 10.0 {
                    Color::BLUE
                } else {
                    Color::RED
                });
                let mut second = children.get(1).unwrap();
                if refreshes {
                    second.refresh();
                }
                second.place_in(Rect::from_xywh(30.0, 0.0, 20.0, 20.0));
            },
        );
        let views = (
            VStack::new((leaf.clone(),)),
            drawing.padding(1.0).background(Color::WHITE),
        );
        // With this one the change is not contained in a small branch, which
        // would be recorded as a whole.
        let below = Leaf::new(10.0, 10.0);
        let content = VStack::new((coloring.children(views), below.clone()))
            .alignment(crate::geometry::Alignment::Leading);
        let mut host = Host::new(content);
        let at = |host: &Host| host.pixels.borrow().buffer().get_pixel(40, 10).unwrap();
        assert_eq!(at(&host), Color::RED.to_bgra());
        leaf.size.set(Size::new(14.0, 10.0));
        below.size.set(Size::new(70.0, 20.0));
        let frame = host.frame();
        let expected = if refreshes { Color::BLUE } else { Color::RED };
        assert_eq!(at(&host), expected.to_bgra());
        if refreshes {
            host.pipeline.request_redraw();
            assert!(frame == host.frame(), "stale pixels");
        }
    }
}

struct X;

impl LayoutValueKey for X {
    type Value = f32;

    fn default_value() -> f32 {
        -1.0
    }
}

struct Y;

impl LayoutValueKey for Y {
    type Value = f32;

    fn default_value() -> f32 {
        -2.0
    }
}

#[test]
fn values_are_found_through_modifiers_and_move_the_child() {
    fn placed(view: impl View) -> Point {
        let by_value = layout(
            |_, _| Size::new(80.0, 80.0),
            |_, children| {
                for mut child in children.iter_mut() {
                    child.place(Point::new(child.value::<X>(), child.value::<Y>()));
                }
            },
        );
        let mut element = by_value
            .children(alloc::vec![Box::new(view) as Box<dyn View>])
            .create_element();
        element.layout(loose(100.0));
        element.children()[0].position()
    }
    let block = || Rectangle::new().frame(5.0, 5.0);
    assert_eq!(placed(block()), Point::new(-1.0, -2.0));
    let valued = move || block().layout_value::<X>(7.0);
    assert_eq!(placed(valued()), Point::new(7.0, -2.0));
    let wrapped = valued().padding(2.0).opacity(0.5).key("a").on_click(|| {});
    assert_eq!(placed(wrapped), Point::new(7.0, -2.0));
    assert_eq!(placed(described(&state(()), move |_| valued())).x, 7.0);
    // The outermost one counts, and others do not hide it.
    let twice = valued()
        .padding(1.0)
        .layout_value::<X>(8.0)
        .layout_value::<Y>(9.0);
    assert_eq!(placed(twice), Point::new(8.0, 9.0));
    // These are for the containers.
    assert_eq!(placed(VStack::new((valued(),))).x, -1.0);
    assert_eq!(placed(crate::views::ScrollView::new(valued())).x, -1.0);

    // A change of only the value.
    let (x, other) = (state(3.0), Leaf::new(5.0, 5.0));
    let by_value = layout(
        |_, children| {
            children.iter_mut().for_each(|mut child| {
                child.measure(loose(20.0));
            });
            Size::new(80.0, 20.0)
        },
        |_, children| {
            for mut child in children.iter_mut() {
                child.place(Point::new(child.value::<X>().max(0.0), 0.0));
            }
        },
    );
    let runs = by_value.runs.clone();
    let leaf = Leaf::new(5.0, 5.0);
    let inner = leaf.clone();
    let moving = described(&x, move |x| inner.clone().layout_value::<X>(x).padding(1.0));
    let mut host = Host::new(by_value.children((moving.key(1u64), other.clone())));
    assert_eq!(host.places()[0].x, 3.0);
    x.set(30.0);
    let counts = [&runs, &leaf.layouts, &other.layouts];
    assert_eq!(host.count(counts), [1, 0, 0]);
    assert_eq!(host.places()[0].x, 30.0);
}

#[test]
fn safe_area_insets_reach_the_layout_and_its_children() {
    let insets = EdgeInsets::new(1.0, 2.0, 3.0, 4.0);
    let seen = Rc::new(Cell::new(EdgeInsets::ZERO));
    let noted = seen.clone();
    let inner = layout(
        move |_, children| {
            noted.set(children.safe_area_insets());
            Size::ZERO
        },
        |_, _| {},
    );
    let outer = layout(
        move |_, children| {
            assert_eq!(children.safe_area_insets(), insets);
            children.get(0).unwrap().measure(loose(10.0))
        },
        |_, _| {},
    );
    let mut element = outer
        .children((inner.children(()).padding(1.0),))
        .create_element();
    element.set_safe_area_insets(insets);
    element.layout(loose(50.0));
    assert_eq!(seen.get(), insets);
}

#[test]
fn describing_the_same_layout_again_needs_no_layout() {
    for same in [true, false] {
        let leaf = Leaf::new(5.0, 5.0);
        let mut stacked = layout(column, place_column);
        stacked.same = same;
        let runs = stacked.runs.clone();
        let (step, inner) = (state(0), leaf.clone());
        let content = described(&step, move |_| {
            stacked.clone().children((inner.clone(), inner.clone()))
        });
        let mut host = Host::new(content);
        step.set(1);
        let expected = if same { 0 } else { 1 };
        assert_eq!(host.count([&runs, &leaf.layouts]), [expected, 0]);
    }
}

#[test]
fn only_the_children_are_hit() {
    let block = || Rectangle::new().frame(10.0, 10.0);
    let apart = layout(
        |_, children| {
            for mut child in children.iter_mut() {
                child.measure(loose(20.0));
            }
            Size::new(50.0, 50.0)
        },
        |_, children| {
            children.get(0).unwrap().place(Point::ZERO);
            children.get(1).unwrap().place(Point::new(70.0, 5.0));
        },
    );
    let below = Rectangle::new().frame(60.0, 60.0);
    let layers = ZStack::new((below, apart.children((block(), block()))))
        .alignment(crate::Alignment::TopLeading);
    let host = Host::new(layers);
    let tree = host.pipeline.element_tree();
    let hit = |x: f32, y: f32| {
        let path = EventDispatcher::new().hit_test_with_path_ids(tree, Point::new(x, y));
        let path = path.unwrap();
        (host.layout().children().iter()).position(|child| path.contains(&child.id()))
    };
    assert_eq!(hit(5.0, 5.0), Some(0));
    assert_eq!(hit(75.0, 10.0), Some(1), "outside of the bounds");
    let path = EventDispatcher::new().hit_test_with_path_ids(tree, Point::new(30.0, 30.0));
    let path = path.unwrap();
    assert!(!path.contains(&host.layout().id()));
    let below = tree.find_element(*path.last().unwrap()).unwrap();
    assert_eq!(below.bounds().size, Size::new(60.0, 60.0));
}

#[test]
fn a_frame_aligns_the_chosen_size_unless_the_layout_fills() {
    for (fills, expected) in [
        (false, Rect::from_xywh(50.0, 50.0, 100.0, 100.0)),
        (true, Rect::from_xywh(0.0, 0.0, 200.0, 200.0)),
    ] {
        let mut fixed = layout(|_, _| Size::new(100.0, 100.0), |_, _| {});
        fixed.fills = fills;
        let mut element = fixed.children(()).frame(200.0, 200.0).create_element();
        element.layout(loose(400.0));
        assert_eq!(find_layout(element.as_ref()).unwrap().bounds(), expected);
        let layout = find_layout(element.as_ref()).unwrap();
        assert_eq!((layout.fill_width(), layout.fill_height()), (fills, fills));
    }
}
