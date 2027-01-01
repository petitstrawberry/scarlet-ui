//! Exercise composed layout, including the local origins inside modifiers.
use crate::{
    color::Color,
    element::{Element, LayoutConstraints, RenderObject},
    geometry::{Alignment, Point, Rect, Size},
    state::State,
    view::{View, ViewExt},
    views::{
        BackgroundRenderObject, Button, Frame, HStack, Rectangle, RectangleRenderObject, Slider,
        SliderRenderObject, Spacer, Surface, SurfaceRole, Text, TextRenderObject, VStack,
        containers::{HStackRenderObject, VStackRenderObject},
    },
};
use alloc::{boxed::Box, vec, vec::Vec};
use core::any::Any;

fn bounds<R: RenderObject + 'static>(root: &dyn Element) -> Vec<Rect> {
    fn walk<R: RenderObject + 'static>(node: &dyn Element, origin: Point, out: &mut Vec<Rect>) {
        let origin = Point::new(origin.x + node.position().x, origin.y + node.position().y);
        if node.render_object().is_some_and(|r| r.as_any().is::<R>()) {
            out.push(Rect {
                origin,
                size: node.bounds().size,
            });
        }
        for child in node.children() {
            walk::<R>(child.as_ref(), origin, out);
        }
    }
    let mut out = Vec::new();
    walk::<R>(root, Point::ZERO, &mut out);
    out
}

fn slider() -> Slider {
    Slider::new(State::new(0.8))
}

fn assert_centers(root: &mut dyn Element, expected_height: Option<f32>) {
    let size = root.layout(LayoutConstraints::loose(600.0, 100.0));
    // A parent's placement must not replace the frame's child-local origin.
    root.set_position(Point::new(17.0, 23.0));
    let label = bounds::<TextRenderObject>(root)[0];
    let track = bounds::<SliderRenderObject>(root)[0];
    let center = 23.0 + size.height / 2.0;
    assert_eq!(
        label.origin.y + label.size.height / 2.0,
        center,
        "label: {label:?}"
    );
    assert_eq!(
        track.origin.y + track.size.height / 2.0,
        center,
        "slider: {track:?}"
    );
    assert_eq!(
        track.size.height,
        crate::views::style::metrics().slider_height
    );
    if let Some(height) = expected_height {
        assert_eq!(size.height, height);
    }
}

#[test]
fn natural_hstack_centers_label_and_slider() {
    let mut row = HStack::new((
        Text::new("Brightness").font_size(12.0),
        slider().frame_width(270.0),
    ))
    .spacing(12.0)
    .create_element();
    assert_centers(row.as_mut(), None);
}

#[test]
fn row_height_alone_centers_natural_children() {
    for height in [32.0, 44.0] {
        let mut row = HStack::new((
            Text::new("Brightness").font_size(12.0),
            slider().frame_width(270.0),
        ))
        .spacing(12.0)
        .frame_height(height)
        .create_element();
        assert_centers(row.as_mut(), Some(height));
    }
}

#[test]
fn individual_frames_center_intrinsic_children() {
    for height in [32.0, 44.0] {
        let mut row = HStack::new((
            Text::new("Brightness").font_size(12.0).frame(112.0, height),
            slider().frame(270.0, height),
        ))
        .spacing(12.0)
        .create_element();
        assert_centers(row.as_mut(), Some(height));
    }
}

#[test]
fn settings_and_disabled_factory_slider_frames_align_with_labels() {
    for (height, enabled) in [(24.0, true), (26.0, false)] {
        let mut row = HStack::new((
            slider().enabled(enabled).frame(270.0, height),
            Text::new("80%").font_size(12.0).frame_width(36.0),
        ))
        .spacing(12.0)
        .create_element();
        assert_centers(row.as_mut(), Some(height));
    }
}

#[test]
fn frame_repositions_intrinsic_child_after_resize_and_preserves_explicit_alignment() {
    let mut root = Text::new("Label")
        .font_size(12.0)
        .frame(120.0, 32.0)
        .create_element();
    for height in [32.0, 44.0, 32.0] {
        root.update(&Text::new("Label").font_size(12.0).frame(120.0, height));
        root.layout(LayoutConstraints::unconstrained());
        let label = bounds::<TextRenderObject>(root.as_ref())[0];
        assert_eq!(label.origin.x + label.size.width / 2.0, 60.0);
        assert_eq!(label.origin.y + label.size.height / 2.0, height / 2.0);
    }
    let mut leading = Text::new("Label")
        .alignment(Alignment::Leading)
        .frame(120.0, 44.0)
        .create_element();
    leading.layout(LayoutConstraints::unconstrained());
    let label = bounds::<TextRenderObject>(leading.as_ref())[0];
    assert_eq!(label.origin.x, 0.0);
    assert_eq!(label.origin.y + label.size.height / 2.0, 22.0);
}

#[test]
fn frame_preserves_controls_that_accept_tight_constraints() {
    let mut button = Button::new("Button").frame(120.0, 44.0).create_element();
    button.layout(LayoutConstraints::unconstrained());
    let child = &button.children()[0];
    assert_eq!(child.position(), Point::ZERO);
    assert_eq!(child.bounds().size, Size::new(120.0, 44.0));
}

#[test]
fn frame_content_alignment_updates_without_expanding_the_unspecified_axis() {
    let label = Text::new("Label").font_size(12.0);
    let mut root = label.clone().frame_width(120.0).create_element();
    for alignment in [Alignment::Leading, Alignment::Trailing, Alignment::Center] {
        let result = root.update(
            &label
                .clone()
                .frame_width(120.0)
                .content_alignment(alignment),
        );
        assert!(matches!(result, crate::element::UpdateResult::Updated));
        let size = root.layout(LayoutConstraints::loose(600.0, 100.0));
        let text = bounds::<TextRenderObject>(root.as_ref())[0];
        assert_eq!(size.height, text.size.height);
        assert_eq!(text.origin, alignment.apply(size, text.size));
    }
}

/// The place of the first stack inside a frame, and that of each square in it.
fn placed(view: impl View, stack: fn(&dyn Any) -> bool) -> (Rect, Vec<Rect>) {
    fn find(
        element: &dyn Element,
        parent: Point,
        found: &mut Vec<Rect>,
        wanted: &dyn Fn(&dyn Any) -> bool,
    ) {
        let position = element.position();
        let origin = Point::new(parent.x + position.x, parent.y + position.y);
        if (element.render_object()).is_some_and(|object| wanted(object.as_any())) {
            found.push(Rect::new(origin, element.bounds().size));
        }
        for child in element.children() {
            find(child.as_ref(), origin, found, wanted);
        }
    }
    let mut root = view.create_element();
    root.layout(LayoutConstraints::loose(600.0, 400.0));
    let (mut stacks, mut squares) = (Vec::new(), Vec::new());
    find(root.as_ref(), Point::ZERO, &mut stacks, &stack);
    find(root.as_ref(), Point::ZERO, &mut squares, &|object| {
        object.is::<RectangleRenderObject>()
    });
    (stacks[0], squares)
}

fn row(view: impl View) -> (Rect, Vec<Rect>) {
    placed(view, |object| object.is::<HStackRenderObject>())
}

fn column(view: impl View) -> (Rect, Vec<Rect>) {
    placed(view, |object| object.is::<VStackRenderObject>())
}

fn square(side: f32) -> Frame<Rectangle> {
    Rectangle::new().frame(side, side)
}

#[test]
fn a_fixed_frame_centers_stacks_that_have_nothing_to_fill_it_with() {
    let (stack, squares) = row(HStack::new((square(10.0),)).frame(34.0, 34.0));
    assert_eq!(stack, Rect::from_xywh(12.0, 12.0, 10.0, 10.0));
    assert_eq!(squares, [stack]);
    let (stack, squares) = column(VStack::new((square(10.0),)).frame(34.0, 34.0));
    assert_eq!(stack, Rect::from_xywh(12.0, 12.0, 10.0, 10.0));
    assert_eq!(squares, [stack]);

    // Across its direction a stack is as large as its largest child, which the
    // others are aligned to.
    let children = (square(10.0), square(20.0));
    let view = HStack::new(children.clone())
        .alignment(Alignment::Top)
        .frame(50.0, 40.0);
    let (stack, squares) = row(view);
    assert_eq!(stack, Rect::from_xywh(10.0, 10.0, 30.0, 20.0));
    assert_eq!(squares[0].origin, Point::new(10.0, 10.0));
    let view = VStack::new(children)
        .alignment(Alignment::Leading)
        .frame(40.0, 50.0);
    let (stack, squares) = column(view);
    assert_eq!(stack, Rect::from_xywh(10.0, 10.0, 20.0, 30.0));
    assert_eq!(squares[0].origin, Point::new(10.0, 10.0));
}

#[test]
fn a_fixed_frame_places_stacks_as_it_is_told() {
    let view = HStack::new((square(10.0),)).frame(34.0, 34.0);
    let (stack, _) = row(view.clone().content_alignment(Alignment::Leading));
    assert_eq!(stack.origin, Point::new(0.0, 12.0));
    let (stack, _) = row(view.content_alignment(Alignment::BottomTrailing));
    assert_eq!(stack.origin, Point::new(24.0, 24.0));
    let view = VStack::new((square(10.0),)).frame(34.0, 34.0);
    let (stack, _) = column(view.content_alignment(Alignment::Top));
    assert_eq!(stack.origin, Point::new(12.0, 0.0));
}

#[test]
fn stacks_with_something_to_fill_a_fixed_frame_fill_it() {
    let (stack, squares) =
        row(HStack::new((square(10.0), Spacer::new(), square(10.0))).frame(60.0, 34.0));
    assert_eq!(stack, Rect::from_xywh(0.0, 12.0, 60.0, 10.0));
    assert_eq!(squares[1].origin.x, 50.0);
    let (stack, squares) =
        column(VStack::new((square(10.0), Spacer::new(), square(10.0))).frame(34.0, 60.0));
    assert_eq!(stack, Rect::from_xywh(12.0, 0.0, 10.0, 60.0));
    assert_eq!(squares[1].origin.y, 50.0);

    // Also across the direction.
    let bar = Rectangle::new().frame(10.0, f32::INFINITY);
    let (stack, squares) = row(HStack::new((bar,)).frame(60.0, 34.0));
    assert_eq!(stack, Rect::from_xywh(25.0, 0.0, 10.0, 34.0));
    assert_eq!(squares[0], stack);
    let bar = Rectangle::new().frame(f32::INFINITY, 10.0);
    let (stack, squares) = column(VStack::new((bar,)).frame(60.0, 34.0));
    assert_eq!(stack, Rect::from_xywh(0.0, 12.0, 60.0, 10.0));
    assert_eq!(squares[0], stack);
    // A row inside fills the column with its spacer.
    let inner = HStack::new((square(10.0), Spacer::new()));
    let (stack, _) = column(VStack::new((inner, square(10.0))).frame(60.0, 34.0));
    assert_eq!(stack, Rect::from_xywh(0.0, 7.0, 60.0, 20.0));
}

#[test]
fn modifiers_stay_around_a_stack_that_a_frame_centers() {
    let view = HStack::new((square(10.0),))
        .padding(2.0)
        .background(Color::RED)
        .border(Color::BLACK, 1.0)
        .frame(34.0, 34.0);
    let mut root = view.create_element();
    root.layout(LayoutConstraints::unconstrained());
    let background = bounds::<BackgroundRenderObject>(root.as_ref())[0];
    assert_eq!(background.size, Size::new(14.0, 14.0));
    assert_eq!(row(view).1[0], Rect::from_xywh(12.0, 12.0, 10.0, 10.0));
    // Of nested frames each centers what it has.
    let view = HStack::new((square(10.0),))
        .frame_width(20.0)
        .frame(40.0, 34.0);
    assert_eq!(row(view).0, Rect::from_xywh(15.0, 12.0, 10.0, 10.0));
}

#[test]
fn panels_and_flexible_frames_offer_stacks_all_of_their_space() {
    let panel = Surface::new(HStack::new((square(10.0),)), SurfaceRole::Structural);
    let (stack, _) = row(panel.frame(34.0, 34.0));
    assert_eq!(stack, Rect::from_xywh(0.0, 0.0, 34.0, 34.0));
    let view = HStack::new((square(10.0),)).frame_width(f32::INFINITY);
    let (stack, _) = row(view);
    assert_eq!(stack.size.width, 600.0);
}

#[test]
fn a_stack_moves_when_it_starts_or_stops_to_fill_its_frame() {
    let view = |fills: bool| {
        let end: Box<dyn View> = if fills {
            Box::new(Spacer::new())
        } else {
            Box::new(square(10.0))
        };
        let children: Vec<Box<dyn View>> = vec![Box::new(square(10.0)), end];
        HStack::new(children).frame(60.0, 34.0)
    };
    let mut root = view(false).create_element();
    for (fills, x) in [(false, 20.0), (true, 0.0), (false, 20.0)] {
        root.update(&view(fills));
        root.layout(LayoutConstraints::loose(600.0, 400.0));
        let stack = bounds::<HStackRenderObject>(root.as_ref())[0];
        assert_eq!(stack.origin.x, x);
    }
}

#[test]
fn a_fixed_frame_places_text_with_modifiers_around_it_like_text_alone() {
    fn text_in(view: impl View) -> Rect {
        let mut root = view.create_element();
        root.layout(LayoutConstraints::loose(600.0, 400.0));
        let texts = bounds::<TextRenderObject>(root.as_ref());
        assert_eq!(texts.len(), 1);
        texts[0]
    }
    let text = Text::new("Label");
    let alone = text_in(text.clone().frame(200.0, 100.0));
    assert!(alone.origin.x > 20.0 && alone.origin.y > 20.0);
    assert_eq!(
        text_in(text.clone().padding(8.0).frame(200.0, 100.0)),
        alone
    );
    let tall = text_in(text.clone().padding(8.0).frame_height(100.0));
    assert_eq!(tall.origin, Point::new(8.0, alone.origin.y));
    let wide = text_in(text.clone().padding(8.0).frame_width(200.0));
    assert_eq!(wide.origin, Point::new(alone.origin.x, 8.0));
    let leading = text.clone().padding(8.0).frame(200.0, 100.0);
    let leading = text_in(leading.content_alignment(Alignment::TopLeading));
    assert_eq!(leading.origin, Point::new(8.0, 8.0));

    // What is drawn around the text stays around it, as around a stack.
    let tag = text.padding(8.0).background(Color::RED);
    let mut root = tag.frame(200.0, 100.0).create_element();
    root.layout(LayoutConstraints::loose(600.0, 400.0));
    assert_eq!(bounds::<TextRenderObject>(root.as_ref())[0], alone);
    let background = bounds::<BackgroundRenderObject>(root.as_ref())[0];
    let around = Size::new(alone.size.width + 16.0, alone.size.height + 16.0);
    assert_eq!(background.size, around);
}
