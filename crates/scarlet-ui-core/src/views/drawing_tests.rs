use super::*;
use crate::accessibility::AccessibilityRole;
use crate::animation::without_animation;
use crate::color::{Color, ColorPalette, ColorScheme};
use crate::compositor::DamageRect;
use crate::element::{ComponentElement, ElementTree};
use crate::event::{Event, MouseEvent, ScrollSource, WheelPhase};
use crate::geometry::Rect;
use crate::pipeline::RenderingPipeline;
use crate::renderer::{BackendFrame, CpuPaintRenderer, PaintBackend, PaintCommand};
use crate::state::{Binding, State, generate_state_id};
use crate::testing::layout_probe::LayoutProbe;
use crate::view::ViewExt;
use crate::views::{HStack, Rectangle, ScrollView, VStack, Window};
use core::cell::{Cell, RefCell};

const SIZE: Size = Size {
    width: 200.0,
    height: 120.0,
};
const RED: Color = Color::RED;
const BLUE: Color = Color::BLUE;

type Count = Rc<Cell<usize>>;

fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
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
    fn new(content: impl View + Clone + 'static) -> Self {
        let renderer = CpuPaintRenderer::new(SIZE, 1000, Color::WHITE);
        let pixels = Rc::new(RefCell::new(renderer));
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_paint_backend(Box::new(Pixels(pixels.clone())));
        let window = Window::new("Test", content).decorated(false);
        let window = window.size(SIZE).background_color(Color::WHITE);
        pipeline.set_root(window.create_element());
        pipeline.resize(SIZE);
        pipeline.layout_initial();
        let mut host = Self { pipeline, pixels };
        host.frame();
        host
    }

    /// Check that nothing on screen is stale. This draws everything again.
    fn check(&mut self) {
        let presented = self.frame();
        self.pipeline.request_redraw();
        assert!(presented == self.frame(), "stale pixels");
    }

    fn frame(&mut self) -> Vec<u32> {
        self.pipeline.render_for_present().unwrap();
        self.pixels.borrow().buffer().as_slice().to_vec()
    }

    fn at(&self, x: u32, y: u32) -> u32 {
        self.pixels.borrow().buffer().get_pixel(x, y).unwrap()
    }

    fn drawing(&self) -> &dyn Element {
        fn find(element: &dyn Element) -> Option<&dyn Element> {
            let object = element.render_object()?;
            if object.as_any().is::<DrawingRenderObject>() {
                return Some(element);
            }
            (element.children().iter()).find_map(|child| find(child.as_ref()))
        }
        let root = self.pipeline.element_tree().root().unwrap();
        find_through(root, &find).unwrap()
    }
}

/// Components have no render object of their own.
fn find_through<'a>(
    element: &'a dyn Element,
    find: &dyn Fn(&'a dyn Element) -> Option<&'a dyn Element>,
) -> Option<&'a dyn Element> {
    find(element).or_else(|| {
        (element.children().iter()).find_map(|child| find_through(child.as_ref(), find))
    })
}

fn pixel(color: Color) -> u32 {
    Host::new(Rectangle::new().fill(color)).at(50, 50)
}

/// Describes its content from a function whenever the state changes.
#[derive(Clone)]
struct Following<T: Clone + 'static, F>(State<T>, F);

impl<T: Clone, V: View + Clone, F: Fn(T) -> V + Clone + 'static> View for Following<T, F> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            Box::new((view.1)(view.0.get()))
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.0]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn fill(ctx: &mut PaintContext<'_>, size: Size, color: Color) {
    ctx.fill_rect(Rect::new(Point::ZERO, size), color);
}

fn plain() -> Drawing {
    Drawing::new(|ctx, size| fill(ctx, size, RED))
}

#[test]
fn it_fills_what_is_offered_and_is_ideal_without_a_limit() {
    let size = |view: Drawing, constraints| {
        let mut tree = ElementTree::new();
        tree.set_root(view.create_element());
        tree.layout(constraints)
    };
    let none = f32::INFINITY;
    let offer = LayoutConstraints::new;
    assert_eq!(
        size(plain(), offer(0.0, 70.0, 0.0, 30.0)),
        Size::new(70.0, 30.0)
    );
    assert_eq!(
        size(plain(), offer(0.0, none, 0.0, none)),
        Size::new(100.0, 100.0)
    );
    let small = plain().ideal_size(20.0, 10.0);
    assert_eq!(
        size(small.clone(), offer(0.0, none, 0.0, 30.0)),
        Size::new(20.0, 30.0)
    );
    assert_eq!(
        size(small.clone(), offer(0.0, 70.0, 0.0, none)),
        Size::new(70.0, 10.0)
    );
    assert_eq!(
        size(small.clone(), offer(50.0, none, 0.0, none)),
        Size::new(50.0, 10.0)
    );
    assert_eq!(
        size(small, offer(0.0, 0.0, 0.0, none)),
        Size::new(0.0, 10.0)
    );
}

#[test]
fn an_equal_value_is_not_drawn_again() {
    let (calls, changes) = (Count::default(), state(0));
    let counted = calls.clone();
    let mut host = Host::new(Following(changes.clone(), move |change: u32| {
        let calls = counted.clone();
        // It changes with every second one.
        Drawing::of(change / 2, move |ctx, size, &value| {
            calls.set(calls.get() + 1);
            fill(ctx, size, if value == 0 { RED } else { BLUE });
        })
        .frame(50.0, 50.0)
        .frame(SIZE.width, SIZE.height)
    }));
    assert_eq!(calls.replace(0), 1);
    changes.set(1);
    host.frame();
    assert_eq!(calls.replace(0), 0);
    changes.set(2);
    host.frame();
    assert_eq!(calls.get(), 1);
    assert_eq!(host.at(100, 60), pixel(BLUE));
    host.check();
}

#[test]
fn a_plain_drawing_is_drawn_with_each_description() {
    let (calls, changes) = (Count::default(), state(RED));
    let counted = calls.clone();
    let mut host = Host::new(Following(changes.clone(), move |color| {
        let calls = counted.clone();
        Drawing::new(move |ctx, size| {
            calls.set(calls.get() + 1);
            fill(ctx, size, color);
        })
    }));
    assert_eq!(calls.replace(0), 1);
    changes.set(BLUE);
    host.frame();
    assert_eq!(calls.replace(0), 1);
    assert_eq!(host.at(50, 50), pixel(BLUE));
    // Nothing is left to do.
    host.frame();
    assert_eq!(calls.get(), 0);
    host.check();
}

/// The value is the same, but not what is drawn.
#[test]
fn an_equal_value_in_another_drawing_is_drawn() {
    let changes = state(0);
    let (one, two) = (state(RED), state(BLUE));
    let mut host = Host::new(Following(changes.clone(), move |change: u32| {
        let shown = if change < 2 { &one } else { &two }.clone();
        match change {
            0 => Drawing::of((), |ctx, size, _| fill(ctx, size, Color::GREEN)),
            _ => Drawing::of((), {
                let shown = shown.clone();
                move |ctx, size, _| fill(ctx, size, shown.get())
            })
            .redraw_on(&shown),
        }
    }));
    for (change, color) in [(1, RED), (2, BLUE), (0, Color::GREEN)] {
        changes.set(change);
        host.frame();
        assert_eq!(host.at(50, 50), pixel(color), "{change}");
    }
}

#[test]
fn clones_of_a_state_are_one_source() {
    let (a, b) = (state(1), state(1));
    let of = |state: &State<i32>| Drawing::of((), |_, _, _| {}).redraw_on(state);
    assert!(of(&a).draws_like(&of(&a.clone())));
    assert!(!of(&a).draws_like(&of(&b)));
    assert!(!of(&a).draws_like(&of(&a).redraw_on(&b)));
    let bound = |state: &State<i32>| {
        let binding = Binding::from(state.clone());
        Drawing::of((), |_, _, _| {}).redraw_on(&binding)
    };
    assert!(bound(&a).draws_like(&bound(&a)));
    assert!(!bound(&a).draws_like(&bound(&b)));
}

#[test]
fn a_state_draws_again_without_a_description_or_a_layout() {
    let (calls, described, laid_out) = (Count::default(), Count::default(), Count::default());
    let (level, other) = (state(10.0_f32), state(RED));
    let view = {
        let (calls, described) = (calls.clone(), described.clone());
        let (level, other, laid_out) = (level.clone(), other.clone(), laid_out.clone());
        Following(state(()), move |()| {
            described.set(described.get() + 1);
            let (calls, shown, color) = (calls.clone(), level.clone(), other.clone());
            let bar = Drawing::new(move |ctx, size| {
                calls.set(calls.get() + 1);
                fill(ctx, Size::new(shown.get(), size.height), color.get());
            });
            let bar = bar.redraw_on(&level).redraw_on(&other);
            VStack::new((bar.frame(100.0, 20.0), LayoutProbe(laid_out.clone())))
        })
    };
    let mut host = Host::new(view);
    let before = (
        described.get(),
        laid_out.get(),
        host.drawing().layout_pass(),
    );
    assert!(before.2.is_some());
    let small = host.frame();
    calls.set(0);
    level.set(80.0);
    assert!(host.frame() != small);
    assert_eq!(calls.replace(0), 1);
    other.set(BLUE);
    host.frame();
    assert_eq!(calls.get(), 1);
    let after = (
        described.get(),
        laid_out.get(),
        host.drawing().layout_pass(),
    );
    assert_eq!(after, before);
    host.check();
}

#[test]
fn a_drawing_that_is_gone_listens_to_nothing() {
    let (level, shown) = (state(0), state(true));
    let listened = level.clone();
    let mut host = Host::new(Following(shown.clone(), move |shown| {
        let count = if shown { 1 } else { 0 };
        VStack::new(alloc::vec![plain().redraw_on(&listened); count])
    }));
    assert_eq!(level.subscriber_count(), 1);
    shown.set(false);
    host.frame();
    assert_eq!(level.subscriber_count(), 0);
}

#[test]
fn scrolling_does_not_draw_again() {
    let calls = Count::default();
    let row = |index: u32| {
        let calls = calls.clone();
        Drawing::new(move |ctx, size| {
            calls.set(calls.get() + 1);
            fill(ctx, size, if index % 2 == 0 { RED } else { BLUE });
        })
        .frame(100.0, 30.0)
    };
    let mut host = Host::new(ScrollView::new(VStack::new(
        (0..12).map(row).collect::<Vec<_>>(),
    )));
    assert_eq!(calls.replace(0), 12);
    let before = host.frame();
    host.pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
        delta_x: 0.0,
        delta_y: -25.0,
        x: 60.0,
        y: 60.0,
        phase: WheelPhase::Moved,
        source: ScrollSource::Trackpad,
    }));
    assert!(host.frame() != before, "it scrolled");
    host.frame();
    assert_eq!(calls.get(), 0);
    host.check();
}

#[test]
fn other_colors_draw_again() {
    let (calls, scheme) = (Count::default(), state(ColorScheme::Light));
    let counted = calls.clone();
    let mut host = Host::new(Following(scheme.clone(), move |scheme| {
        let calls = counted.clone();
        Drawing::of((), move |ctx, size, _| {
            calls.set(calls.get() + 1);
            fill(ctx, size, ColorPalette::current().surface());
        })
        .color_scheme(scheme)
    }));
    let light = host.at(50, 50);
    calls.set(0);
    without_animation(|| scheme.set(ColorScheme::Dark));
    host.frame();
    assert_eq!(calls.get(), 1);
    assert_ne!(host.at(50, 50), light);
    host.check();
}

#[test]
fn another_size_draws_again() {
    let (calls, width) = (Count::default(), state(40.0));
    let counted = calls.clone();
    let mut host = Host::new(Following(width.clone(), move |width: f32| {
        let calls = counted.clone();
        Drawing::of((), move |ctx, size, _| {
            calls.set(calls.get() + 1);
            fill(ctx, size, RED);
        })
        .frame(width, 40.0)
        .frame(SIZE.width, SIZE.height)
    }));
    calls.set(0);
    width.set(120.0);
    host.frame();
    assert_eq!(calls.get(), 1);
    assert_eq!(host.at(145, 60), pixel(RED));
    host.check();
}

#[test]
fn another_ideal_size_is_laid_out() {
    let ideal = state(20.0);
    let mut host = Host::new(Following(ideal.clone(), |ideal: f32| {
        let drawing = Drawing::of((), |ctx, size, _| fill(ctx, size, RED));
        ScrollView::new(VStack::new((drawing.ideal_size(50.0, ideal),)))
    }));
    for height in [60.0, 30.0] {
        ideal.set(height);
        host.frame();
        assert_eq!(host.drawing().bounds().size.height, height);
    }
}

#[test]
fn what_is_drawn_outside_goes_away_again() {
    let wide = state(true);
    let mut host = Host::new(Following(wide.clone(), |wide| {
        let over = if wide { 15.0 } else { 0.0 };
        let around = EdgeInsets::new(over, over, over, over);
        Drawing::of(wide, move |ctx, size, _| {
            let rect = Rect::from_xywh(
                -over,
                -over,
                size.width + 2.0 * over,
                size.height + 2.0 * over,
            );
            ctx.fill_rect(rect, RED);
        })
        .paint_outsets(around)
        .frame(40.0, 40.0)
        .frame(SIZE.width, SIZE.height)
    }));
    let outside = (70, 60);
    assert_eq!(host.at(outside.0, outside.1), pixel(RED));
    wide.set(false);
    host.frame();
    assert_eq!(host.at(outside.0, outside.1), pixel(Color::WHITE));
    assert_eq!(host.at(100, 60), pixel(RED));
    host.check();
}

fn figure() -> Drawing {
    Drawing::new(|ctx, size| {
        fill(ctx, size, ColorPalette::current().surface());
        ctx.push_clip(Rect::from_xywh(0.0, 0.0, 30.0, size.height));
        ctx.fill_circle(Point::new(25.0, 20.0), 15.0, RED);
        ctx.pop_clip();
        ctx.draw_text(Point::new(4.0, 4.0), "Text", BLUE, 12.0);
        ctx.stroke_line(
            alloc::vec![Point::new(5.0, 35.0), Point::new(60.0, 10.0)],
            2.0,
            BLUE,
        );
    })
}

#[test]
fn it_looks_the_same_drawn_at_its_place() {
    let place = Point::new(30.0, 20.0);
    let content = figure().frame(80.0, 40.0);
    let shown = Host::new(
        VStack::new((content,))
            .padding_insets(EdgeInsets::new(place.x, place.y, 0.0, 0.0))
            .frame(SIZE.width, SIZE.height)
            .content_alignment(crate::geometry::Alignment::TopLeading),
    );
    let drawing = shown.drawing();
    let mut ctx = PaintContext::new();
    ctx.fill_rect(Rect::new(Point::ZERO, SIZE), Color::WHITE);
    drawing.render_object().unwrap().paint(&mut ctx, place);
    let mut renderer = CpuPaintRenderer::new(SIZE, 1000, Color::WHITE);
    renderer.execute_with_damage(&ctx, None);
    let shown = shown.pixels.borrow().buffer().as_slice().to_vec();
    assert!(shown == renderer.buffer().as_slice());
}

#[test]
fn state_that_is_left_open_ends_with_the_drawing() {
    let careful: fn(&mut PaintContext<'_>, Size) = |ctx, size| {
        ctx.push_clip(Rect::from_xywh(0.0, 0.0, 10.0, 10.0));
        ctx.set_opacity(0.5);
        fill(ctx, size, RED);
        ctx.set_opacity(1.0);
        ctx.pop_clip();
    };
    let careless: [fn(&mut PaintContext<'_>, Size); 2] = [
        |ctx, size| {
            ctx.push_clip(Rect::from_xywh(0.0, 0.0, 10.0, 10.0));
            ctx.set_opacity(0.5);
            fill(ctx, size, RED);
        },
        |ctx, size| {
            ctx.pop_clip();
            ctx.push_clip(Rect::from_xywh(0.0, 0.0, 10.0, 10.0));
            ctx.set_opacity(0.5);
            fill(ctx, size, RED);
            ctx.pop_clip();
            ctx.pop_clip();
        },
    ];
    let content = |draw: fn(&mut PaintContext<'_>, Size)| {
        let next = Rectangle::new().fill(BLUE).frame(40.0, 40.0);
        HStack::new((Drawing::new(draw).frame(40.0, 40.0), next)).clip()
    };
    let expected = Host::new(content(careful)).frame();
    for draw in careless {
        assert!(Host::new(content(draw)).frame() == expected);
        let view = Drawing::new(draw);
        let element = view.create_element();
        for origin in [Point::ZERO, Point::new(5.0, 5.0)] {
            let mut ctx = PaintContext::new();
            element.render_object().unwrap().paint(&mut ctx, origin);
            // An opacity is kept in a recording of its own.
            let [PaintCommand::DrawTransformed { list, .. }] = ctx.commands() else {
                panic!("{:?}", ctx.commands());
            };
            let flat = list.context();
            let count = |kind: fn(&PaintCommand) -> bool| {
                flat.commands().iter().filter(|c| kind(c)).count()
            };
            assert_eq!(count(|c| matches!(c, PaintCommand::PushClip { .. })), 1);
            assert_eq!(count(|c| matches!(c, PaintCommand::PopClip)), 1);
        }
    }
}

#[test]
fn it_is_a_picture_that_speaks_once_it_has_a_label() {
    let labels = |view: Host| {
        let nodes = view.pipeline.accessibility_tree().nodes;
        (nodes.iter())
            .filter(|node| node.properties.role == AccessibilityRole::Image)
            .map(|node| node.properties.label.clone())
            .collect::<Vec<_>>()
    };
    assert!(labels(Host::new(plain())).is_empty());
    let named = plain().accessibility_label("Load of the last hour");
    assert_eq!(labels(Host::new(named)), ["Load of the last hour"]);
}

#[test]
fn an_idle_window_draws_nothing() {
    let calls = Count::default();
    let counted = calls.clone();
    let mut host = Host::new(Drawing::new(move |_, _| counted.set(counted.get() + 1)));
    calls.set(0);
    host.frame();
    host.frame();
    assert_eq!(calls.get(), 0);
}

#[test]
fn an_opacity_is_part_of_the_one_around_it() {
    let show = |opacity: Option<f32>| {
        let drawing = Drawing::new(move |ctx, size| {
            if let Some(opacity) = opacity {
                ctx.set_opacity(opacity);
            }
            fill(ctx, size, RED);
        });
        let next = Rectangle::new().fill(BLUE).frame(40.0, 40.0);
        let both = HStack::new((drawing.frame(40.0, 40.0), next)).spacing(0.0);
        Host::new(both.opacity(0.5).frame(SIZE.width, SIZE.height))
    };
    let pixels = |host: Host| (host.at(80, 60), host.at(120, 60));
    let (drawn, next) = pixels(show(None));
    assert_eq!(pixels(show(Some(1.0))), (drawn, next));
    let (faint, unchanged) = pixels(show(Some(0.5)));
    assert_eq!(unchanged, next);
    // A quarter of red over white.
    assert!(((faint >> 8) & 0xff).abs_diff(191) <= 1, "{faint:x}");
}

#[test]
fn numbers_that_make_no_sense_do_no_harm() {
    let shown = |view: Drawing| {
        let mut host = Host::new(ScrollView::new(VStack::new((view.frame_width(50.0),))));
        host.check();
    };
    for odd in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -50.0, 1e30] {
        shown(plain().ideal_size(odd, odd));
        let around = EdgeInsets::new(odd, odd, odd, odd);
        let mut around = Host::new(plain().paint_outsets(around));
        around.check();
        assert_eq!(around.at(50, 50), pixel(RED), "{odd}");
        shown(Drawing::new(move |ctx, _| {
            ctx.push_clip(Rect::from_xywh(odd, 0.0, odd, 10.0));
            ctx.pop_clip();
            ctx.set_opacity(odd);
            ctx.fill_circle(Point::new(odd, 3.0), odd, RED);
            ctx.fill_rounded_rect(Rect::from_xywh(0.0, 0.0, odd, 4.0), odd, RED);
            ctx.stroke_line(
                alloc::vec![Point::new(0.0, odd), Point::new(3.0, 3.0)],
                odd,
                RED,
            );
            ctx.stroke_arc(Point::new(5.0, 5.0), odd, 0.0, 1.0, 3.0, RED);
            ctx.stroke_line(alloc::vec![], 2.0, RED);
        }));
    }
}
