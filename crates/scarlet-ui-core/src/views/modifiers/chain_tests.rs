//! A chain in one element has to behave like the elements it stands for.

use super::*;
use crate::animation::{Animation, with_animation};
use crate::element::ElementId;
use crate::geometry::{Alignment, EdgeInsets};
use crate::pipeline::{MountContext, PipelineId};
use crate::view::ViewExt;
use crate::views::{ContentMode, Frame, Spacer, Text};
use alloc::rc::Rc;

/// A view of a type that is only known here, with or without its modifiers.
#[derive(Clone)]
struct Erased {
    view: Rc<dyn View>,
    transparent: bool,
}

impl View for Erased {
    fn create_element(&self) -> Box<dyn Element> {
        self.view.create_element()
    }

    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        self.view.listenables()
    }

    fn as_any(&self) -> &dyn Any {
        self.view.as_any()
    }

    fn layout_modifier(&self) -> Option<&dyn LayoutModifier> {
        self.view.layout_modifier().filter(|_| self.transparent)
    }
}

struct Random(u32);

impl Random {
    fn below(&mut self, end: u32) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 12) % end
    }

    fn length(&mut self) -> f32 {
        self.below(90) as f32
    }

    fn alignment(&mut self) -> Alignment {
        [
            Alignment::Center,
            Alignment::Leading,
            Alignment::TopLeading,
            Alignment::BottomTrailing,
        ][self.below(4) as usize]
    }

    fn constraints(&mut self) -> LayoutConstraints {
        let mut axis = || {
            let max = self.length() * 2.0;
            match self.below(4) {
                0 => (0.0, f32::INFINITY),
                1 => (max, max),
                2 => (max * 0.5, max),
                _ => (0.0, max),
            }
        };
        let ((min_width, max_width), (min_height, max_height)) = (axis(), axis());
        LayoutConstraints {
            min_width,
            max_width,
            min_height,
            max_height,
        }
    }
}

/// Describe a chain whose kinds of modifiers follow from `shape`.
fn chain(shape: u32, random: &mut Random, transparent: bool) -> Erased {
    let mut kinds = Random(shape);
    let erase = |view: Rc<dyn View>| Erased { view, transparent };
    let mut view = match kinds.below(3) {
        0 => erase(Rc::new(Spacer::new())),
        1 => erase(Rc::new(Text::new("words that can wrap").line_limit(None))),
        _ => erase(Rc::new(Text::new("text"))),
    };
    for _ in 0..2 + kinds.below(4) {
        view = match kinds.below(6) {
            0 => {
                let [left, right, top, bottom] = [(); 4].map(|()| random.length() / 6.0);
                let insets = EdgeInsets::new(top, right, bottom, left);
                erase(Rc::new(view.padding_insets(insets)))
            }
            1 => erase(Rc::new(view.alignment(random.alignment()))),
            2 => erase(Rc::new(
                Frame::height(view, random.length()).content_alignment(random.alignment()),
            )),
            3 => erase(Rc::new(
                Frame::width(view, f32::INFINITY).min_height(random.length()),
            )),
            4 => {
                let ratio = Some(random.length() / 30.0).filter(|_| random.below(4) != 0);
                let mode = [ContentMode::Fit, ContentMode::Fill][random.below(2) as usize];
                erase(Rc::new(view.aspect_ratio(ratio, mode)))
            }
            _ => erase(Rc::new(view.frame(random.length(), random.length()))),
        };
    }
    view
}

fn count(element: &dyn Element) -> usize {
    1 + element
        .children()
        .iter()
        .map(|child| count(child.as_ref()))
        .sum::<usize>()
}

/// Where the innermost element is, and what it was offered.
fn leaf(element: &dyn Element) -> (Point, Size, Option<LayoutConstraints>) {
    match element.children().first() {
        Some(child) => {
            let (point, size, constraints) = leaf(child.as_ref());
            let origin = element.position();
            (
                Point::new(point.x + origin.x, point.y + origin.y),
                size,
                constraints,
            )
        }
        None => (
            element.position(),
            element.bounds().size,
            element.last_layout_constraints(),
        ),
    }
}

/// Whether anything takes a pointer at this point.
fn hit(element: &dyn Element, point: Point) -> bool {
    let origin = element.position();
    let local = Point::new(point.x - origin.x, point.y - origin.y);
    element.hit_test(point) || element.children().iter().any(|c| hit(c.as_ref(), local))
}

fn assert_same(one: &dyn Element, many: &dyn Element, context: &str) {
    assert_eq!(one.bounds(), many.bounds(), "{context}");
    assert_eq!(one.fill_width(), many.fill_width(), "{context}");
    assert_eq!(one.fill_height(), many.fill_height(), "{context}");
    let (at, size, offer) = leaf(one);
    let (expected, expected_size, expected_offer) = leaf(many);
    assert!(
        (at.x - expected.x).abs() < 0.001 && (at.y - expected.y).abs() < 0.001,
        "{context}: {at:?} instead of {expected:?}"
    );
    assert_eq!((size, offer), (expected_size, expected_offer), "{context}");
    for x in -2..12 {
        for y in -2..12 {
            let point = Point::new(x as f32 * 15.3, y as f32 * 15.3);
            assert_eq!(hit(one, point), hit(many, point), "{context}, {point:?}");
        }
    }
}

#[test]
fn one_element_lays_out_like_an_element_for_each_modifier() {
    for seed in 0..600 {
        let views = |step: u32| {
            [true, false]
                .map(|transparent| chain(seed, &mut Random(seed * 1000 + step), transparent))
        };
        let mut elements = views(0).map(|view| view.create_element());
        assert_eq!(count(elements[0].as_ref()), 2);
        assert!(count(elements[1].as_ref()) > 2);
        let context = MountContext::new(PipelineId::default());
        for element in &mut elements {
            element.mount(&context);
        }
        let id: ElementId = elements[0].id();
        let mut random = Random(seed);
        for step in 1..8 {
            let constraints = random.constraints();
            let sizes = elements.each_mut().map(|e| e.layout(constraints));
            let context = format!("seed {seed}, step {step}, {constraints:?}");
            assert_eq!(sizes[0], sizes[1], "{context}");
            assert_same(elements[0].as_ref(), elements[1].as_ref(), &context);
            let animated = random.below(2) == 0;
            for (element, view) in elements.iter_mut().zip(views(step)) {
                let mut update = || element.update(&view);
                if animated {
                    with_animation(Animation::linear(Duration::from_millis(100)), update);
                } else {
                    update();
                }
                advance(element.as_mut(), Duration::from_millis(40));
            }
        }
        assert_eq!(elements[0].id(), id);
        for element in &mut elements {
            element.unmount();
        }
    }
}

fn advance(element: &mut dyn Element, elapsed: Duration) {
    element.advance_visual_animation(elapsed);
    for child in element.children_mut() {
        advance(child.as_mut(), elapsed);
    }
}

#[test]
fn a_changed_leaf_is_laid_out_without_the_parents() {
    let view = Text::new("text")
        .padding(4.0)
        .alignment(Alignment::Leading)
        .frame(200.0, 30.0);
    let mut element = view.create_element();
    let size = element.layout(LayoutConstraints::loose(500.0, 500.0));
    let next = Text::new("longer text")
        .padding(4.0)
        .alignment(Alignment::Leading)
        .frame(200.0, 30.0);
    element.update(&next);
    assert_eq!(element.relayout_child(0), Some(true));
    assert_eq!(element.bounds().size, size);
    let intrinsic = Text::new("text").padding(4.0).padding(2.0);
    let mut element = intrinsic.create_element();
    element.layout(LayoutConstraints::loose(500.0, 500.0));
    element.update(&Text::new("longer text").padding(4.0).padding(2.0));
    assert_eq!(element.relayout_child(0), Some(false));
}
