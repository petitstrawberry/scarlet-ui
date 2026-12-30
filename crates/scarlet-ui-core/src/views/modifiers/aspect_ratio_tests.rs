use super::*;
use crate::color::Color;
use crate::pipeline::RenderingPipeline;
use crate::state::{State, generate_state_id};
use crate::testing::layout_probe::LayoutProbe;
use crate::view::ViewExt;
use crate::views::rebuilt::Rebuilt;
use crate::views::{HStack, Rectangle, Text, VStack, Window};
use ContentMode::{Fill, Fit};
use alloc::format;
use alloc::rc::Rc;
use core::cell::Cell;

const ANY: f32 = f32::INFINITY;

/// A leaf of 10 by 10 that takes the size it is told to.
fn leaf() -> LayoutProbe {
    LayoutProbe(Rc::new(Cell::new(0)))
}

/// The size of the view, and the bounds of its content.
fn arranged(view: &dyn View, offer: LayoutConstraints) -> (Size, Rect) {
    let mut element = view.create_element();
    let size = element.layout(offer);
    assert_eq!(element.bounds().size, size);
    (size, element.children()[0].bounds())
}

#[test]
fn each_offer_gives_the_size_of_its_mode() {
    let offer = LayoutConstraints::new;
    let size = Size::new;
    let at = Rect::from_xywh;
    let rows = [
        // Both sides limited, by the width, by the height, and exactly right.
        (
            2.,
            Fit,
            offer(0., 100., 0., 80.),
            size(100., 50.),
            at(0., 0., 100., 50.),
        ),
        (
            2.,
            Fit,
            offer(0., 100., 0., 20.),
            size(40., 20.),
            at(0., 0., 40., 20.),
        ),
        (
            2.,
            Fit,
            offer(0., 100., 0., 50.),
            size(100., 50.),
            at(0., 0., 100., 50.),
        ),
        (
            2.,
            Fill,
            offer(0., 100., 0., 80.),
            size(100., 80.),
            at(-30., 0., 160., 80.),
        ),
        (
            2.,
            Fill,
            offer(0., 100., 0., 20.),
            size(100., 20.),
            at(0., -15., 100., 50.),
        ),
        (
            2.,
            Fill,
            offer(0., 100., 0., 50.),
            size(100., 50.),
            at(0., 0., 100., 50.),
        ),
        // A tight offer is the size, and the content is in the middle of it.
        (
            1.,
            Fit,
            LayoutConstraints::tight(100., 60.),
            size(100., 60.),
            at(20., 0., 60., 60.),
        ),
        (
            1.,
            Fill,
            LayoutConstraints::tight(100., 60.),
            size(100., 60.),
            at(0., -20., 100., 100.),
        ),
        // A minimum above the size, with and without a limit.
        (
            2.,
            Fit,
            offer(0., 100., 70., 80.),
            size(100., 70.),
            at(0., 10., 100., 50.),
        ),
        (
            2.,
            Fit,
            offer(0., 100., 90., ANY),
            size(100., 90.),
            at(0., 20., 100., 50.),
        ),
        // One side limited: the other follows, in both modes.
        (
            2.,
            Fit,
            offer(0., 100., 0., ANY),
            size(100., 50.),
            at(0., 0., 100., 50.),
        ),
        (
            2.,
            Fill,
            offer(0., 100., 0., ANY),
            size(100., 50.),
            at(0., 0., 100., 50.),
        ),
        (
            2.,
            Fit,
            offer(0., ANY, 0., 100.),
            size(200., 100.),
            at(0., 0., 200., 100.),
        ),
        (
            2.,
            Fill,
            offer(0., ANY, 0., 100.),
            size(200., 100.),
            at(0., 0., 200., 100.),
        ),
        // Nothing limited: the content of 10 by 10 loses a part of one side.
        (
            2.,
            Fit,
            offer(0., ANY, 0., ANY),
            size(10., 5.),
            at(0., 0., 10., 5.),
        ),
        (
            0.5,
            Fill,
            offer(0., ANY, 0., ANY),
            size(5., 10.),
            at(0., 0., 5., 10.),
        ),
        // No room, and limits that contradict each other.
        (
            2.,
            Fit,
            offer(0., 0., 0., 0.),
            size(0., 0.),
            at(0., 0., 0., 0.),
        ),
        (
            2.,
            Fit,
            offer(120., 100., 90., 80.),
            size(120., 90.),
            at(10., 20., 100., 50.),
        ),
    ];
    for (ratio, mode, offer, size, content) in rows {
        let found = arranged(&leaf().aspect_ratio(ratio, mode), offer);
        assert_eq!(found, (size, content), "{ratio}, {mode:?}, {offer:?}");
    }
}

#[test]
fn rounding_stays_within_the_offer_or_covers_it() {
    for step in 1..400 {
        let ratio = step as f32 * 0.0137;
        let offer = LayoutConstraints::loose(33.3 + step as f32 * 0.7, 71.7);
        let (_, fit) = arranged(&leaf().aspect_ratio(ratio, Fit), offer);
        assert!(fit.size.width <= offer.max_width && fit.size.height <= offer.max_height);
        let (_, fill) = arranged(&leaf().aspect_ratio(ratio, Fill), offer);
        assert!(fill.size.width >= offer.max_width && fill.size.height >= offer.max_height);
    }
}

#[test]
fn without_a_ratio_the_content_keeps_its_own() {
    let view = || Rectangle::new().frame(40.0, 20.0).clip();
    let within = LayoutConstraints::loose(100.0, 100.0);
    let (size, _) = arranged(&view().aspect_ratio(None, Fit), within);
    assert_eq!(size, Size::new(100.0, 50.0));
    let (size, _) = arranged(
        &view().aspect_ratio(None, Fit),
        LayoutConstraints::unconstrained(),
    );
    assert_eq!(size, Size::new(40.0, 20.0));
    // Nothing has no ratio.
    let (size, _) = arranged(
        &Rectangle::new()
            .frame(0.0, 0.0)
            .clip()
            .aspect_ratio(None, Fit),
        within,
    );
    assert_eq!(size, Size::ZERO);
}

#[test]
fn an_impossible_ratio_leaves_the_content_as_it_is() {
    let offers = [
        LayoutConstraints::loose(100.0, 50.0),
        LayoutConstraints::tight(30.0, 70.0),
        LayoutConstraints::unconstrained(),
    ];
    for ratio in [0.0, -2.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for (mode, offer) in [Fit, Fill].into_iter().flat_map(|m| offers.map(|o| (m, o))) {
            let view = leaf().aspect_ratio(ratio, mode);
            let plain = leaf().create_element().layout(offer);
            assert_eq!(
                arranged(&view, offer),
                (plain, Rect::new(Point::ZERO, plain)),
                "{ratio}, {mode:?}, {offer:?}"
            );
            // Also if the number is not equal to itself.
            let calls = Rc::new(Cell::new(0));
            let view = || LayoutProbe(calls.clone()).aspect_ratio(ratio, mode);
            assert!(!matches!(
                view().create_element().update(&view()),
                UpdateResult::Updated
            ));
        }
    }
    // So far from one that the other side has no length.
    for (ratio, offer) in [
        (f32::MIN_POSITIVE, LayoutConstraints::loose(100.0, ANY)),
        (f32::MAX, LayoutConstraints::loose(ANY, 100.0)),
    ] {
        let (size, content) = arranged(&leaf().aspect_ratio(ratio, Fit), offer);
        assert_eq!((size, content.size), (Size::new(10.0, 10.0), size));
    }
}

fn count(element: &dyn Element) -> usize {
    1 + (element.children().iter())
        .map(|child| count(child.as_ref()))
        .sum::<usize>()
}

#[test]
fn a_chain_with_a_frame_and_padding_is_one_element() {
    let view = |ratio: f32| {
        leaf()
            .padding(5.0)
            .aspect_ratio(ratio, Fit)
            .padding(10.0)
            .frame(220.0, 120.0)
    };
    let mut element = view(1.0).create_element();
    assert_eq!(count(element.as_ref()), 2);
    let size = element.layout(LayoutConstraints::loose(500.0, 500.0));
    assert_eq!(size, Size::new(220.0, 120.0));
    let content = |element: &dyn Element| element.children()[0].bounds();
    assert_eq!(
        content(element.as_ref()),
        Rect::from_xywh(65.0, 15.0, 90.0, 90.0)
    );

    let id = element.id();
    element.update(&view(4.0));
    element.layout(LayoutConstraints::loose(500.0, 500.0));
    assert_eq!(element.id(), id);
    assert_eq!(
        content(element.as_ref()),
        Rect::from_xywh(15.0, 40.0, 190.0, 40.0)
    );
}

#[test]
fn overflowing_content_can_be_hit() {
    let offer = LayoutConstraints::tight(100.0, 20.0);
    let filled = || Rectangle::new().aspect_ratio(1.0, Fill);
    let mut element = filled().create_element();
    element.layout(offer);
    assert!(!element.keeps_hits_inside());
    let mut element = filled().padding(2.0).create_element();
    element.layout(offer);
    assert!(!element.keeps_hits_inside());
    let mut element = Rectangle::new().aspect_ratio(1.0, Fit).create_element();
    element.layout(offer);
    assert!(element.keeps_hits_inside());
}

/// Content that fills the space must not make a stack stretch the view.
#[test]
fn a_stack_leaves_filling_content_at_its_ratio() {
    let screen = |chained: bool| -> Shared {
        let fill = Rectangle::new().frame(f32::INFINITY, f32::INFINITY);
        // In a chain, and as an element of its own.
        if chained {
            Shared(Rc::new(fill.aspect_ratio(2.0, Fit)))
        } else {
            Shared(Rc::new(fill.clip().aspect_ratio(2.0, Fit)))
        }
    };
    for chained in [true, false] {
        let element = screen(chained).create_element();
        assert!(!element.fill_width() && !element.fill_height());
        for offer in [
            LayoutConstraints::loose(300.0, 800.0),
            LayoutConstraints::new(0.0, 300.0, 800.0, ANY),
        ] {
            let stack = VStack::new((screen(chained), leaf())).spacing(0.0);
            let mut element = stack.create_element();
            element.layout(offer);
            let bounds = [0, 1].map(|at| element.children()[at].bounds());
            assert_eq!(bounds[0].size, Size::new(300.0, 150.0), "{offer:?}");
            assert_eq!(bounds[1].origin.y, 150.0);
        }
        let stack = HStack::new((leaf(), screen(chained), leaf())).spacing(0.0);
        let mut element = stack.create_element();
        element.layout(LayoutConstraints::loose(300.0, 40.0));
        assert_eq!(
            element.children()[1].bounds(),
            Rect::from_xywh(10.0, 0.0, 80.0, 40.0)
        );
        assert_eq!(element.children()[2].bounds().origin.x, 90.0);
    }
    // A frame around it decides, and so does the content without a ratio.
    let fill = || Rectangle::new().frame(f32::INFINITY, f32::INFINITY);
    let outside = fill().aspect_ratio(2.0, Fit).frame_width(f32::INFINITY);
    let element = outside.create_element();
    assert!(element.fill_width() && !element.fill_height());
    let element = fill().aspect_ratio(0.0, Fit).create_element();
    assert!(element.fill_width() && element.fill_height());
}

#[derive(Clone)]
struct Shared(Rc<dyn View>);

impl View for Shared {
    fn create_element(&self) -> Box<dyn Element> {
        self.0.create_element()
    }

    fn as_any(&self) -> &dyn Any {
        self.0.as_any()
    }
}

fn own_size(pipeline: &mut RenderingPipeline) -> Size {
    fn find(element: &dyn Element) -> Option<Size> {
        let object = element.render_object();
        if object.is_some_and(|object| object.as_any().is::<AspectRatioRenderObject>()) {
            return Some(element.bounds().size);
        }
        element.children().iter().find_map(|c| find(c.as_ref()))
    }
    pipeline.render_for_present().unwrap();
    find(pipeline.element_tree().root().unwrap()).unwrap()
}

/// Its content is offered a tight size at last, which must not hide that its
/// own size, and with it the ratio, is another one now.
#[test]
fn the_own_ratio_follows_a_change_below() {
    let wide = State::new(generate_state_id(), false);
    let content = Rebuilt::new(wide.clone(), |wide| {
        let width = if wide { 40.0 } else { 10.0 };
        Rectangle::new().fill(Color::BLACK).frame(width, 10.0)
    });
    let view = VStack::new((Text::new("Above"), content.aspect_ratio(None, Fit)));
    let mut pipeline = RenderingPipeline::new();
    let window = Window::new("Test", view).decorated(false);
    pipeline.set_root(window.size(Size::new(200.0, 400.0)).create_element());
    pipeline.layout_initial();
    assert_eq!(own_size(&mut pipeline), Size::new(200.0, 200.0));
    wide.set(true);
    assert_eq!(own_size(&mut pipeline), Size::new(200.0, 50.0));
}

/// Whatever is offered, and also if the limits contradict each other.
#[test]
fn no_offer_is_too_strange() {
    let sides = [f32::NAN, ANY, -ANY, -5.0, 0.0, 1e-40, 7.0, 1e30, f32::MAX];
    for ratio in [1e-40, 0.5, 1e30, f32::MAX] {
        for (width, height) in sides.into_iter().flat_map(|w| sides.map(|h| (w, h))) {
            for mode in [Fit, Fill] {
                let view = || leaf().frame(3.0, 4.0).aspect_ratio(ratio, mode);
                let offer = LayoutConstraints::loose(width, height);
                let size = view().create_element().layout(offer);
                let told = format!("{ratio}, {mode:?}, {offer:?}: {size:?}");
                assert!(size.width.is_finite() && size.height.is_finite(), "{told}");
                for offer in [
                    LayoutConstraints::tight(width, height),
                    LayoutConstraints::new(width, height, height, width),
                ] {
                    view().create_element().layout(offer);
                }
            }
        }
    }
}
