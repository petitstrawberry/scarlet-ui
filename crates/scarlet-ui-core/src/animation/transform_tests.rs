use super::transition_tests::*;
use crate::{
    element::Element,
    event::{Event, MouseButton, MouseEvent, TouchChange, TouchFrame, TouchPhase},
    pipeline::RenderingPipeline,
    prelude::*,
    renderer::{CpuPaintRenderer, DisplayList, PaintCommand, PaintContext},
    views::{Slider, Spacer, VStack, ZStack},
};
use alloc::{boxed::Box, rc::Rc, sync::Arc, vec::Vec};
use core::cell::{Cell, RefCell};

const RED: u32 = 0xffff_0000;
const BLACK: u32 = 0xff00_0000;

/// A 40 by 20 block centered in the window.
fn red() -> impl View + Clone {
    Spacer::new().frame(40.0, 20.0).background(Color::RED)
}

fn centered(view: impl View + Clone) -> Box<dyn View> {
    Box::new(ZStack::new((view,)).frame(SIZE.width, SIZE.height))
}

fn render(body: fn(()) -> Box<dyn View>, retained: bool) -> Vec<u32> {
    let (_, mut pipeline) = start((), retained, body);
    frame(&mut pipeline)
}

/// Bounds of the red pixels, as left, top, right, bottom.
fn extent(pixels: &[u32]) -> (usize, usize, usize, usize) {
    let width = SIZE.width as usize;
    let points = pixels
        .iter()
        .enumerate()
        .filter(|(_, pixel)| **pixel == RED)
        .map(|(index, _)| (index % width, index / width));
    points.fold((width, width, 0, 0), |(l, t, r, b), (x, y)| {
        (l.min(x), t.min(y), r.max(x + 1), b.max(y + 1))
    })
}

#[test]
fn scale_and_quarter_turns_cover_exact_pixels_around_their_anchor() {
    for retained in [false, true] {
        let plain = render(|_| centered(red()), retained);
        assert_eq!(extent(&plain), (40, 50, 80, 70));
        let cases: [(fn(()) -> Box<dyn View>, (usize, usize, usize, usize)); 8] = [
            (|_| centered(red().scale_effect(2.0)), (20, 40, 100, 80)),
            (|_| centered(red().scale_effect(0.5)), (50, 55, 70, 65)),
            (
                |_| centered(red().scale_effect_xy(-2.0, 1.0)),
                (20, 50, 100, 70),
            ),
            (
                |_| centered(red().scale_effect(2.0).anchor(Alignment::TopLeading)),
                (40, 50, 120, 90),
            ),
            (|_| centered(red().rotation_effect(90.0)), (50, 40, 70, 80)),
            (
                |_| centered(red().rotation_effect(-270.0)),
                (50, 40, 70, 80),
            ),
            (
                |_| centered(red().rotation_effect(90.0).anchor(Alignment::BottomLeading)),
                (40, 70, 60, 110),
            ),
            (
                |_| centered(red().rotation_effect(90.0).scale_effect_xy(1.0, 2.0)),
                (50, 20, 70, 100),
            ),
        ];
        for (index, (body, expected)) in cases.into_iter().enumerate() {
            assert_eq!(
                extent(&render(body, retained)),
                expected,
                "case {index}, retained {retained}"
            );
        }
        for body in [
            (|_| centered(red().scale_effect(1.0))) as fn(()) -> Box<dyn View>,
            |_| centered(red().rotation_effect(360.0)),
            |_| centered(red().rotation_effect(f32::NAN)),
        ] {
            assert!(render(body, retained) == plain);
        }
        let gone = render(|_| centered(red().scale_effect(0.0)), retained);
        assert!(gone.iter().all(|pixel| *pixel == BLACK));
    }
}

#[test]
fn a_slanted_edge_is_smooth_and_nearly_covers_its_area() {
    let pixels = render(|_| centered(red().rotation_effect(30.0)), true);
    let coverage: u32 = pixels.iter().map(|pixel| (pixel >> 16) & 255).sum();
    assert!((coverage as f32 / 255.0 - 800.0).abs() < 12.0);
    let blended = pixels
        .iter()
        .filter(|pixel| ![BLACK, RED].contains(pixel))
        .count();
    assert!(blended > 60);
    assert_eq!(at(&pixels, 60, 60), RED);
    // The far corner of the unrotated block is uncovered.
    assert_eq!(at(&pixels, 41, 68), BLACK);
}

/// A card with most kinds of paint, plus content around and over it.
fn card(state: (f32, f32, bool)) -> Box<dyn View> {
    let (scale, degrees, on) = state;
    let content = VStack::new((
        Text::new("Hag").color(Color::WHITE),
        Button::new("Go"),
        Spacer::new()
            .frame(30.0, 6.0)
            .background(if on { Color::GREEN } else { Color::RED })
            .offset(8.0, 0.0),
        Text::new("clip clip clip")
            .frame(40.0, 10.0)
            .clip_radius(4.0)
            .opacity(0.6),
    ))
    .spacing(2.0)
    .padding(4.0)
    .surface_shadow(ElevationRole::Overlay)
    .border_rounded(Color::BLUE, 1.0, 6.0);
    Box::new(
        ZStack::new((
            Spacer::new()
                .frame(120.0, 30.0)
                .background(Color::rgb(0.1, 0.2, 0.3)),
            content.scale_effect(scale).rotation_effect(degrees),
            Text::new("over").offset(20.0, 20.0),
        ))
        .frame(SIZE.width, SIZE.height),
    )
}

#[test]
fn every_animated_frame_matches_a_full_repaint() {
    for retained in [false, true] {
        let (state, mut pipeline) = start((1.0, 0.0, false), retained, card);
        let rest = frame(&mut pipeline);
        for (target, step) in [
            ((1.4, 0.0, false), 100),
            ((1.4, 50.0, true), 130),
            ((0.6, -30.0, true), 90),
            ((1.0, 0.0, false), 100),
        ] {
            with_animation(
                Animation::spring(core::time::Duration::from_millis(500), 0.6),
                || state.set(target),
            );
            frame(&mut pipeline);
            for _ in 0..7 {
                tick(&mut pipeline, step);
            }
        }
        assert!(!pipeline.has_visual_animation());
        // Back at rest, the wrapper leaves no trace.
        assert!(frame(&mut pipeline) == rest);
        // Content changes inside a resting transform repaint it too.
        state.set((1.2, 15.0, false));
        let before = frame(&mut pipeline);
        state.set((1.2, 15.0, true));
        assert!(frame(&mut pipeline) != before);
    }
}

fn find<'a>(element: &'a dyn Element, name: &str) -> Option<&'a dyn Element> {
    if element.type_name_debug().contains(name) {
        return Some(element);
    }
    element
        .children()
        .iter()
        .find_map(|child| find(child.as_ref(), name))
}

fn press(pipeline: &mut RenderingPipeline, x: f32, y: f32) {
    for event in [
        MouseEvent::Moved { x, y },
        MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x,
            y,
            click_count: 1,
        },
        MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            x,
            y,
            click_count: 1,
        },
    ] {
        pipeline.handle_event(&Event::Mouse(event));
    }
}

std::thread_local! {
    static HITS: Cell<usize> = const { Cell::new(0) };
    static MOVES: RefCell<Vec<(f32, f32)>> = const { RefCell::new(Vec::new()) };
}

#[test]
fn input_follows_transformed_content() {
    let (_, mut pipeline) = start((), true, |_| {
        centered(
            red()
                .on_click(|| HITS.set(HITS.get() + 1))
                .rotation_effect(90.0)
                .scale_effect(1.5),
        )
    });
    // Drawn as 30 by 60 around (60, 60).
    for (x, y, hits) in [
        (60.0, 60.0, 1),
        (60.0, 33.0, 2),
        (46.0, 88.0, 3),
        (42.0, 60.0, 3),
        (78.0, 60.0, 3),
        (60.0, 92.0, 3),
    ] {
        press(&mut pipeline, x, y);
        assert_eq!(HITS.get(), hits, "at {x},{y}");
    }
    HITS.set(0);
    let (_, mut pipeline) = start((), true, |_| {
        centered(
            red()
                .on_click(|| HITS.set(HITS.get() + 1))
                .scale_effect(0.0),
        )
    });
    press(&mut pipeline, 60.0, 60.0);
    assert_eq!(HITS.get(), 0);
}

#[test]
fn handlers_receive_coordinates_of_the_untransformed_view() {
    MOVES.take();
    let (_, mut pipeline) = start((), true, |_| {
        centered(
            red()
                .on_mouse_move(|x, y| MOVES.with_borrow_mut(|moves| moves.push((x, y))))
                .rotation_effect(90.0)
                .scale_effect(2.0),
        )
    });
    // Turned clockwise and doubled: the view's top left is at the top right.
    for (x, y) in [(79.0, 20.0), (79.0, 98.0), (41.0, 21.0)] {
        pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x, y }));
    }
    let mut moves = MOVES.take();
    moves.dedup();
    for (index, (x, y)) in [(0.0, 0.5), (39.0, 0.5), (0.5, 19.5)]
        .into_iter()
        .enumerate()
    {
        assert!((moves[index].0 - x).abs() < 0.001, "{moves:?}");
        assert!((moves[index].1 - y).abs() < 0.001, "{moves:?}");
    }
    assert_eq!(moves.len(), 3);
}

#[test]
fn a_rotated_slider_tracks_mouse_and_touch_along_its_own_axis() {
    let slider = |value: State<f32>| -> Box<dyn View> {
        Box::new(
            ZStack::new((Slider::new(value).frame_width(100.0).rotation_effect(90.0),))
                .frame(SIZE.width, SIZE.height),
        )
    };
    let run = |touch: bool| {
        let value = State::new(crate::generate_state_id(), 0.5f32);
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("Slider", VStack::new(alloc::vec![slider(value.clone())]))
                .decorated(false)
                .size(SIZE)
                .create_element(),
        );
        pipeline.layout_initial();
        frame(&mut pipeline);
        for (step, y) in [60.0, 80.0, 100.0].into_iter().enumerate() {
            if touch {
                let phase = [TouchPhase::Down, TouchPhase::Move, TouchPhase::Move][step];
                let time_ns = step as u64 * 16_000_000;
                pipeline.handle_event(&Event::TouchFrame(TouchFrame {
                    seat_id: 0,
                    serial: 0,
                    time_ns,
                    changes: alloc::vec![TouchChange {
                        seat_id: 0,
                        serial: 0,
                        time_ns,
                        id: 1,
                        phase,
                        x: 60.0,
                        y,
                        pressure: None,
                        touch_major: None,
                    }],
                }));
            } else if step == 0 {
                pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
                    button: MouseButton::Left,
                    x: 60.0,
                    y,
                    click_count: 1,
                }));
            } else {
                pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x: 60.0, y }));
            }
        }
        value.get()
    };
    assert!(run(false) > 0.8, "mouse: {}", run(false));
    assert!(run(true) > 0.8, "touch: {}", run(true));
}

#[test]
fn an_animated_transform_reuses_the_recorded_content() {
    #[derive(Default)]
    struct Lists(
        Rc<RefCell<Vec<(Affine, Arc<DisplayList>)>>>,
        Option<CpuPaintRenderer>,
    );
    impl crate::renderer::PaintBackend for Lists {
        fn resize(&mut self, _: Size, _: u32) {}
        fn supports_retained_display_lists(&self) -> bool {
            true
        }
        fn render<'a>(
            &'a mut self,
            context: &PaintContext<'_>,
            background: Color,
            _: Option<&[Rect]>,
            _: Option<&[crate::compositor::DamageRect]>,
        ) -> crate::Result<crate::renderer::BackendFrame<'a>> {
            fn collect(context: &PaintContext<'_>, out: &mut Vec<(Affine, Arc<DisplayList>)>) {
                for command in context.commands() {
                    match command {
                        PaintCommand::DrawTransformed { transform, list } => {
                            out.push((*transform, Arc::clone(list)));
                        }
                        PaintCommand::DrawDisplayList { list, .. } => collect(list.context(), out),
                        _ => {}
                    }
                }
            }
            collect(context, &mut self.0.borrow_mut());
            let renderer = self
                .1
                .get_or_insert_with(|| CpuPaintRenderer::new(SIZE, 1000, background));
            renderer.execute(context);
            Ok(crate::renderer::BackendFrame::Cpu {
                buffer: renderer.buffer(),
            })
        }
    }
    let state = State::new(crate::generate_state_id(), (1.0, 20.0, false));
    let mut pipeline = RenderingPipeline::new();
    let backend = Lists::default();
    let lists = Rc::clone(&backend.0);
    pipeline.set_paint_backend(Box::new(backend));
    pipeline.set_root(
        Window::new(
            "Reuse",
            Host {
                state: state.clone(),
                body: card,
            },
        )
        .decorated(false)
        .size(SIZE)
        .create_element(),
    );
    pipeline.layout_initial();
    pipeline.render_for_present().unwrap();
    with_animation(linear(400), || state.set((1.0, 60.0, false)));
    for _ in 0..3 {
        pipeline.advance_visual_animations(MS(100));
        pipeline.render_for_present().unwrap();
    }
    let lists = lists.borrow();
    assert!(lists.len() >= 3);
    let tail = &lists[lists.len() - 3..];
    assert!(tail.windows(2).all(|pair| pair[0].0 != pair[1].0));
    assert!(
        tail.windows(2)
            .all(|pair| Arc::ptr_eq(&pair[0].1, &pair[1].1))
    );
}

#[test]
fn backdrop_filters_stay_outside_a_transform() {
    let mut inner = PaintContext::new();
    inner.fill_rect(Rect::from_xywh(0.0, 0.0, 10.0, 10.0), Color::RED);
    inner.push_clip(Rect::from_xywh(0.0, 0.0, 30.0, 30.0));
    inner.backdrop_filter_rounded_rect(
        Rect::from_xywh(5.0, 5.0, 20.0, 20.0),
        4.0,
        6.0,
        Color::WHITE.with_opacity(0.25),
    );
    inner.fill_rect(Rect::from_xywh(8.0, 8.0, 4.0, 4.0), Color::BLUE);
    inner.pop_clip();
    let list = inner.into_display_list();

    let mut upright = PaintContext::new();
    let double = Affine::scale_rotate(2.0, 2.0, 0.0, Point::new(-10.0, 0.0));
    upright.draw_transformed(double, Arc::clone(&list));
    let shape = upright
        .commands()
        .iter()
        .map(core::mem::discriminant)
        .collect::<Vec<_>>();
    assert_eq!(shape.len(), 5, "{:?}", upright.commands());
    assert_eq!(shape[0], shape[4]);
    assert!(matches!(
        upright.commands()[2],
        PaintCommand::BackdropFilterRoundedRect { rect, corner_radius: 8.0, blur_radius: 12.0, .. }
            if rect == Rect::from_xywh(20.0, 10.0, 40.0, 40.0)
    ));
    assert!(matches!(
        upright.commands()[1],
        PaintCommand::PushClip { rect, .. } if rect == Rect::from_xywh(10.0, 0.0, 60.0, 60.0)
    ));

    let mut turned = PaintContext::new();
    turned.draw_transformed(Affine::scale_rotate(1.0, 1.0, 10.0, Point::ZERO), list);
    let [PaintCommand::DrawTransformed { list, .. }] = turned.commands() else {
        panic!("{:?}", turned.commands());
    };
    assert!(!list.reads_backdrop());
    assert!(list.context().commands().iter().any(|command| matches!(
        command,
        PaintCommand::BackdropFilterRoundedRect { blur_radius: 0.0, tint, .. } if tint.a == 1.0
    )));
}

#[test]
fn scale_and_rotation_transitions_run_in_and_out() {
    type Body = fn(bool) -> Box<dyn View>;
    for retained in [false, true] {
        let grow: Body = |on| centered(on.then(|| red().transition(Transition::scale(0.0))));
        let (state, mut pipeline) = start(false, retained, grow);
        with_animation(linear(400), || state.set(true));
        assert!(frame(&mut pipeline).iter().all(|pixel| *pixel == BLACK));
        tick(&mut pipeline, 200);
        assert_eq!(extent(&frame(&mut pipeline)), (50, 55, 70, 65));
        tick(&mut pipeline, 200);
        assert_eq!(extent(&frame(&mut pipeline)), (40, 50, 80, 70));
        with_animation(linear(400), || state.set(false));
        frame(&mut pipeline);
        tick(&mut pipeline, 200);
        assert_eq!(extent(&frame(&mut pipeline)), (50, 55, 70, 65));
        assert!(tick(&mut pipeline, 200).iter().all(|pixel| *pixel == BLACK));

        let turn: Body = |on| {
            centered(on.then(|| {
                red()
                    .transition(Transition::rotation(180.0).combined(Transition::offset(10.0, 0.0)))
            }))
        };
        let (state, mut pipeline) = start(false, retained, turn);
        with_animation(linear(400), || state.set(true));
        frame(&mut pipeline);
        // Halfway: a quarter turn about its own, moved center.
        tick(&mut pipeline, 200);
        assert_eq!(extent(&frame(&mut pipeline)), (55, 40, 75, 80));
    }
}

#[test]
fn affine_maps_compose_invert_and_reject_degenerate_ones() {
    let map = Affine::scale_rotate(2.0, 3.0, 40.0, Point::new(5.0, 7.0));
    let inverse = map.inverse().unwrap();
    let point = inverse.apply(map.apply(Point::new(11.0, -4.0)));
    assert!((point.x - 11.0).abs() < 1e-4 && (point.y + 4.0).abs() < 1e-4);
    let fixed = map.apply(Point::new(5.0, 7.0));
    assert!((fixed.x - 5.0).abs() < 1e-4 && (fixed.y - 7.0).abs() < 1e-4);
    let other = Affine::scale_rotate(1.0, -1.0, 10.0, Point::ZERO);
    let (both, steps) = (
        map.then_inner(other).apply(Point::new(3.0, 2.0)),
        map.apply(other.apply(Point::new(3.0, 2.0))),
    );
    assert!((both.x - steps.x).abs() < 1e-4 && (both.y - steps.y).abs() < 1e-4);
    assert!(
        Affine::scale_rotate(0.0, 1.0, 10.0, Point::ZERO)
            .inverse()
            .is_none()
    );
    assert!(
        Affine::scale_rotate(f32::INFINITY, 1.0, 0.0, Point::ZERO)
            .inverse()
            .is_none()
    );
}

#[test]
fn select_popups_and_text_carets_report_window_positions() {
    let text = State::new(
        crate::generate_state_id(),
        alloc::string::String::from("ab"),
    );
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_root(
        Window::new(
            "Field",
            ZStack::new((TextField::new(text).frame(80.0, 30.0).rotation_effect(90.0),))
                .frame(SIZE.width, SIZE.height),
        )
        .decorated(false)
        .size(SIZE)
        .create_element(),
    );
    pipeline.layout_initial();
    frame(&mut pipeline);
    press(&mut pipeline, 60.0, 60.0);
    let root = pipeline.element_tree().root().unwrap();
    assert!(find(root, "").is_some());
    let state = pipeline.element_tree().focused_text_input_state().unwrap();
    // The caret is upright in the field, so it lies flat in the window.
    assert!(state.cursor_rect.size.width > state.cursor_rect.size.height);
    assert!(state.input_rect.size.height > state.input_rect.size.width);
    assert!(state.input_rect.contains(state.cursor_rect.center()));
}
