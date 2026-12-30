use super::*;
use crate::{
    element::{ComponentElement, Element, ElementId},
    generate_state_id,
    pipeline::{PipelineId, RenderingPipeline},
    prelude::*,
    renderer::{CpuPaintRenderer, PresentedFrame},
    views::{Either, Spacer, VStack, modifiers::TransitionRenderObject},
};
use alloc::{boxed::Box, collections::BTreeMap, vec, vec::Vec};
use core::{any::Any, cell::RefCell, time::Duration};

pub(super) const SIZE: Size = Size::new(120.0, 120.0);
pub(super) const MS: fn(u64) -> Duration = Duration::from_millis;

/// A component whose body is chosen by the test.
#[derive(Clone)]
pub(super) struct Host<T: Clone + 'static> {
    pub state: State<T>,
    pub body: fn(T) -> Box<dyn View>,
}
impl<T: Clone + 'static> View for Host<T> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |host| {
            (host.body)(host.state.get())
        }))
    }
    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.state]
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(super) fn start<T: Clone + PartialEq + Send + Sync + 'static>(
    value: T,
    retained: bool,
    body: fn(T) -> Box<dyn View>,
) -> (State<T>, RenderingPipeline) {
    let state = State::new(generate_state_id(), value);
    let mut pipeline = RenderingPipeline::new();
    if retained {
        pipeline.set_paint_backend(Box::new(super::tests::RetainedPixels(
            CpuPaintRenderer::new(SIZE, 1000, Color::BLACK),
        )));
    }
    pipeline.set_root(
        Window::new(
            "Transition",
            Host {
                state: state.clone(),
                body,
            },
        )
        .decorated(false)
        .background_color(Color::BLACK)
        .size(SIZE)
        .create_element(),
    );
    pipeline.layout_initial();
    frame(&mut pipeline);
    (state, pipeline)
}

pub(super) fn snapshot(pipeline: &mut RenderingPipeline) -> Option<Vec<u32>> {
    let PresentedFrame::Cpu { buffer, .. } = pipeline.render_for_present().unwrap() else {
        return None;
    };
    let pixels = (0..SIZE.height as u32)
        .flat_map(|y| (0..SIZE.width as u32).map(move |x| (x, y)))
        .map(|(x, y)| buffer.get_pixel(x, y).unwrap())
        .collect();
    Some(pixels)
}

std::thread_local! {
    static ON_SCREEN: RefCell<BTreeMap<PipelineId, Vec<u32>>> = const { RefCell::new(BTreeMap::new()) };
}

/// Present incrementally and check the result against a full repaint. An idle
/// frame leaves the previous picture on screen, so that has to match too.
///
/// A channel may be one step off. What is transformed is rasterized from another
/// origin when less of it is repainted, and the coverage of an edge that lies
/// right between two steps is then rounded the other way.
pub(super) fn frame(pipeline: &mut RenderingPipeline) -> Vec<u32> {
    let id = pipeline.element_tree().pipeline_id();
    let incremental =
        snapshot(pipeline).or_else(|| ON_SCREEN.with_borrow(|screen| screen.get(&id).cloned()));
    pipeline.request_redraw();
    let full = snapshot(pipeline).expect("a requested redraw presents");
    if let Some(incremental) = incremental {
        let same = |a: u32, b: u32| {
            let mut channels = a.to_be_bytes().into_iter().zip(b.to_be_bytes());
            channels.all(|(a, b)| a.abs_diff(b) <= 1)
        };
        let stale = (0..full.len()).filter(|index| !same(incremental[*index], full[*index]));
        let stale: Vec<_> = stale
            .map(|index| (index % SIZE.width as usize, index / SIZE.width as usize))
            .collect();
        assert!(
            stale.is_empty(),
            "incremental frame left {} stale pixels, first {:?}, last {:?} {:x?}",
            stale.len(),
            stale.first(),
            stale.last(),
            stale
                .first()
                .map(|(x, y)| (at(&incremental, *x, *y), at(&full, *x, *y)))
        );
    }
    ON_SCREEN.with_borrow_mut(|screen| screen.insert(id, full.clone()));
    full
}

pub(super) fn tick(pipeline: &mut RenderingPipeline, ms: u64) -> Vec<u32> {
    pipeline.advance_visual_animations(MS(ms));
    frame(pipeline)
}

pub(super) fn at(pixels: &[u32], x: usize, y: usize) -> u32 {
    pixels[y * SIZE.width as usize + x]
}

fn block(color: Color) -> impl View + Clone {
    Spacer::new().frame(40.0, 20.0).background(color)
}

pub(super) fn visit(element: &dyn Element, visitor: &mut impl FnMut(&dyn Element)) {
    visitor(element);
    for child in element.children() {
        visit(child.as_ref(), visitor);
    }
}

/// Identity, displayed top edge in the window and opacity of each transition.
fn transitions(pipeline: &RenderingPipeline) -> Vec<(ElementId, f32, f32)> {
    fn walk(element: &dyn Element, y: f32, found: &mut Vec<(ElementId, f32, f32)>) {
        let y = y + element.position().y;
        if let Some(object) = element
            .render_object()
            .and_then(|object| object.as_any().downcast_ref::<TransitionRenderObject>())
        {
            found.push((
                element.id(),
                y + object.offset().y,
                object.subtree_opacity(),
            ));
        }
        for child in element.children() {
            walk(child.as_ref(), y, found);
        }
    }
    let mut found = Vec::new();
    walk(pipeline.element_tree().root().unwrap(), 0.0, &mut found);
    found
}

fn count(pipeline: &RenderingPipeline) -> usize {
    let mut count = 0;
    visit(pipeline.element_tree().root().unwrap(), &mut |_| count += 1);
    count
}

pub(super) fn linear(ms: u64) -> Animation {
    Animation::linear(MS(ms))
}

fn stack(rows: Vec<Box<dyn View>>) -> Box<dyn View> {
    Box::new(
        VStack::new(rows)
            .spacing(10.0)
            .frame(120.0, 120.0)
            .content_alignment(Alignment::Top)
            .alignment(Alignment::Top),
    )
}

/// Red, an optional green view, blue.
fn optional(show: bool) -> Box<dyn View> {
    stack(vec![
        Box::new(block(Color::RED)),
        Box::new(show.then(|| block(Color::GREEN).transition(Transition::opacity()))),
        Box::new(block(Color::BLUE)),
    ])
}

#[test]
fn optional_view_fades_while_siblings_glide_and_layout_changes_at_once() {
    for retained in [false, true] {
        let (show, mut pipeline) = start(false, retained, optional);
        let (hidden, resting) = (frame(&mut pipeline), count(&pipeline));
        let (_, mut shown_pipeline) = start(true, retained, optional);
        let shown = frame(&mut shown_pipeline);
        // An absent view takes neither space nor spacing.
        assert_eq!(at(&hidden, 60, 35), Color::BLUE.to_bgra());
        assert_eq!(at(&shown, 60, 35), Color::GREEN.to_bgra());
        assert_eq!(at(&shown, 60, 65), Color::BLUE.to_bgra());

        with_animation(linear(100), || show.set(true));
        assert!(
            frame(&mut pipeline) == hidden,
            "starts from the old picture"
        );
        let middle = tick(&mut pipeline, 50);
        assert_eq!(transitions(&pipeline)[0].2, 0.5);
        // Blue is halfway from y=30 to y=60.
        assert_eq!(at(&middle, 60, 64), Color::BLUE.to_bgra());
        assert_eq!(at(&middle, 60, 66), Color::BLACK.to_bgra());
        assert!(tick(&mut pipeline, 50) == shown);
        assert!(!pipeline.has_visual_animation());

        with_animation(linear(100), || show.set(false));
        assert!(frame(&mut pipeline) == shown);
        tick(&mut pipeline, 50);
        assert_eq!(transitions(&pipeline)[0].2, 0.5);
        assert!(tick(&mut pipeline, 50) == hidden);
        assert_eq!(count(&pipeline), resting, "the removed view is released");
        assert!(!pipeline.has_visual_animation());
    }
}

#[test]
fn changes_without_an_animation_are_immediate() {
    let (show, mut pipeline) = start(false, false, optional);
    let (_, mut shown) = start(true, false, optional);
    let hidden = frame(&mut pipeline);
    show.set(true);
    assert!(frame(&mut pipeline) == frame(&mut shown));
    assert!(!pipeline.has_visual_animation());
    without_animation(|| show.set(false));
    assert!(frame(&mut pipeline) == hidden);
    assert!(transitions(&pipeline).is_empty());

    // A transition can bring its own animation, which `without_animation` stops.
    let own = |show: bool| {
        let transition = Transition::opacity().animation(linear(100).repeat_forever(true));
        stack(vec![Box::new(
            show.then(|| block(Color::GREEN).transition(transition)),
        )])
    };
    let (show, mut pipeline) = start(true, false, own);
    show.set(false);
    frame(&mut pipeline);
    tick(&mut pipeline, 50);
    assert_eq!(transitions(&pipeline)[0].2, 0.5);
    tick(&mut pipeline, 50);
    assert!(
        transitions(&pipeline).is_empty(),
        "repetition cannot trap it"
    );
    show.set(true);
    frame(&mut pipeline);
    tick(&mut pipeline, 100);
    without_animation(|| show.set(false));
    frame(&mut pipeline);
    assert!(transitions(&pipeline).is_empty());
}

#[test]
fn interrupted_removal_returns_the_same_view_from_where_it_is() {
    let (show, mut pipeline) = start(true, true, optional);
    let shown = frame(&mut pipeline);
    let id = transitions(&pipeline)[0].0;
    with_animation(linear(100), || show.set(false));
    frame(&mut pipeline);
    let middle = tick(&mut pipeline, 50);
    with_animation(linear(100), || show.set(true));
    assert!(frame(&mut pipeline) == middle, "no jump on interruption");
    assert_eq!(transitions(&pipeline)[0].0, id);
    tick(&mut pipeline, 50);
    assert_eq!(transitions(&pipeline)[0].2, 0.75);
    assert!(tick(&mut pipeline, 50) == shown);
}

fn list(items: Vec<usize>) -> Box<dyn View> {
    let colors = [Color::RED, Color::GREEN, Color::BLUE, Color::WHITE];
    stack(
        items
            .into_iter()
            .map(|item| {
                Box::new(
                    block(colors[item])
                        .transition(Transition::opacity().combined(Transition::offset(20.0, 0.0)))
                        .key(item),
                ) as Box<dyn View>
            })
            .collect(),
    )
}

#[test]
fn keyed_rows_enter_leave_and_reorder_together() {
    for retained in [false, true] {
        let (items, mut pipeline) = start(vec![0, 1, 2], retained, list);
        let ids: Vec<_> = transitions(&pipeline).iter().map(|row| row.0).collect();
        let before = frame(&mut pipeline);
        with_animation(linear(100), || items.set(vec![2, 3, 0]));
        frame(&mut pipeline);
        tick(&mut pipeline, 50);
        let rows = transitions(&pipeline);
        assert_eq!(rows.len(), 4);
        let row = |id| rows.iter().find(|row| row.0 == id).unwrap();
        assert_eq!((row(ids[0]).1, row(ids[0]).2), (30.0, 1.0));
        assert_eq!((row(ids[1]).1, row(ids[1]).2), (30.0, 0.5));
        assert_eq!((row(ids[2]).1, row(ids[2]).2), (30.0, 1.0));
        let after = tick(&mut pipeline, 50);
        let (_, mut fresh) = start(vec![2, 3, 0], retained, list);
        assert!(after == frame(&mut fresh));
        assert_eq!(transitions(&pipeline)[2].0, ids[0]);

        // A second change while the first is running, then back again.
        with_animation(linear(100), || items.set(vec![0]));
        frame(&mut pipeline);
        tick(&mut pipeline, 30);
        with_animation(Animation::spring(MS(100), 0.7), || items.set(vec![0, 1, 2]));
        frame(&mut pipeline);
        assert_eq!(transitions(&pipeline).len(), 4, "row 3 is still leaving");
        for _ in 0..10 {
            tick(&mut pipeline, 10);
        }
        assert!(frame(&mut pipeline) == before);
        assert_eq!(transitions(&pipeline).len(), 3);
    }
}

#[test]
fn leaving_views_receive_no_input_or_focus() {
    let (show, mut pipeline) = start(true, false, |show| {
        stack(vec![
            Box::new(show.then(|| {
                TextField::new(State::new(generate_state_id(), "text".into()))
                    .frame(100.0, 40.0)
                    .transition(Transition::opacity())
            })),
            Box::new(Spacer::new().frame(1.0, 1.0)),
        ])
    });
    let point = Point::new(60.0, 20.0);
    let target = pipeline.element_tree().keyboard_focus_candidates()[0];
    assert_eq!(
        pipeline.element_tree().hit_test(point).unwrap().id(),
        target
    );
    for event in [
        MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            click_count: 1,
            x: 60.0,
            y: 20.0,
        },
        MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            click_count: 1,
            x: 60.0,
            y: 20.0,
        },
    ] {
        pipeline.handle_event(&Event::Mouse(event));
    }
    frame(&mut pipeline);
    assert!(pipeline.focused_text_input_state().is_some());

    with_animation(linear(100), || show.set(false));
    frame(&mut pipeline);
    tick(&mut pipeline, 50);
    let tree = pipeline.element_tree();
    assert!(tree.find_element(target).is_some(), "still painted");
    assert!(tree.keyboard_focus_candidates().is_empty());
    assert!(tree.keyboard_focus_claims().is_empty());
    assert!(tree.focused_text_input_state().is_none());
    assert!(tree.hit_test(point).is_none_or(|hit| hit.id() != target));
}

#[test]
fn switching_branches_or_keys_presents_both_views() {
    let (page, mut pipeline) = start(0usize, true, |page| {
        let view = |color| block(color).transition(Transition::push(Edge::Trailing));
        stack(vec![if page < 2 {
            Box::new(if page == 0 {
                Either::A(view(Color::RED))
            } else {
                Either::B(Text::new("B").transition(Transition::opacity()))
            })
        } else {
            Box::new(view(Color::BLUE).key(page))
        }])
    });
    let first = frame(&mut pipeline);
    let id = transitions(&pipeline)[0].0;
    with_animation(linear(100), || page.set(1));
    frame(&mut pipeline);
    tick(&mut pipeline, 50);
    assert_eq!(transitions(&pipeline).len(), 2);
    with_animation(linear(100), || page.set(0));
    frame(&mut pipeline);
    tick(&mut pipeline, 60);
    tick(&mut pipeline, 60);
    assert!(frame(&mut pipeline) == first);
    assert_eq!(transitions(&pipeline).len(), 1);
    assert_eq!(transitions(&pipeline)[0].0, id);

    for next in [2, 3] {
        with_animation(linear(100), || page.set(next));
        frame(&mut pipeline);
        tick(&mut pipeline, 50);
        assert_eq!(transitions(&pipeline).len(), 2);
        tick(&mut pipeline, 50);
        assert_eq!(transitions(&pipeline).len(), 1);
    }
}

#[test]
fn cancelling_animations_releases_leaving_views_and_settles_siblings() {
    let (show, mut pipeline) = start(true, false, optional);
    with_animation(linear(100), || show.set(false));
    frame(&mut pipeline);
    tick(&mut pipeline, 20);
    pipeline.cancel_animations();
    let (_, mut hidden) = start(false, false, optional);
    assert!(frame(&mut pipeline) == frame(&mut hidden));
    assert!(transitions(&pipeline).is_empty());
    assert!(!pipeline.has_visual_animation());
}

#[test]
fn many_leaving_views_are_released_together() {
    let (items, mut pipeline) = start((0..100).collect::<Vec<usize>>(), true, |items| {
        stack(
            items
                .into_iter()
                .map(|item| {
                    Box::new(
                        Spacer::new()
                            .frame(10.0, 1.0)
                            .transition(Transition::slide())
                            .key(item),
                    ) as Box<dyn View>
                })
                .collect(),
        )
    });
    with_animation(linear(100), || items.set(vec![5]));
    frame(&mut pipeline);
    assert_eq!(transitions(&pipeline).len(), 100);
    tick(&mut pipeline, 100);
    assert_eq!(transitions(&pipeline).len(), 1);
}

#[test]
fn transitions_combine_and_split_by_direction() {
    let fade = Transition::opacity();
    let both = fade.combined(Transition::offset(3.0, f32::NAN));
    assert_eq!(both.insertion.hidden, [0.0, 3.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    let push = Transition::push(Edge::Bottom);
    assert_eq!(push.insertion.hidden, [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0]);
    assert_eq!(push.removal.hidden, [0.0, 0.0, 0.0, 0.0, -1.0, 1.0, 0.0]);
    let spin = Transition::scale(0.5)
        .combined(Transition::scale(0.5).anchor(Alignment::Top))
        .combined(Transition::rotation(-90.0));
    assert_eq!(spin.removal.hidden, [1.0, 0.0, 0.0, 0.0, 0.0, 0.25, -90.0]);
    assert_eq!(spin.removal.anchor, Some(Alignment::Top));
    let split = Transition::asymmetric(Transition::identity(), fade);
    assert_eq!(split.insertion.hidden, super::transition::IDENTITY);
    assert_eq!(split.removal.hidden[0], 0.0);
}

/// A view that comes with every kind of movement and a fade.
fn arriving(show: bool) -> Box<dyn View> {
    let transition = Transition::push(Edge::Leading)
        .combined(Transition::scale(0.5))
        .combined(Transition::rotation(45.0))
        .animation(Animation::spring(MS(400), 0.5));
    stack(vec![
        Box::new(show.then(|| block(Color::GREEN).transition(transition))),
        Box::new(block(Color::BLUE)),
    ])
}

fn arriving_with_motion(show: bool) -> Box<dyn View> {
    Box::new(VStack::new(vec![arriving(show)]).reduce_motion(false))
}

#[test]
fn a_transition_only_fades_where_motion_is_reduced() {
    crate::update_system_preferences(|preferences| preferences.reduces_motion = Some(true));
    let (show, mut pipeline) = start(false, false, arriving);
    with_animation(linear(1000), || show.set(true));
    frame(&mut pipeline);
    let pixels = tick(&mut pipeline, 50);
    // It has its place and size, and is on its way there only in opacity.
    let [(_, top, opacity)] = transitions(&pipeline)[..] else {
        panic!("one transition");
    };
    assert_eq!(top, 0.0);
    assert!(opacity > 0.0 && opacity < 1.0);
    assert_ne!(at(&pixels, 41, 1), Color::BLACK.to_bgra());
    assert_eq!(at(&pixels, 41, 1), at(&pixels, 60, 10));
    assert_eq!(at(&pixels, 60, 35), Color::BLUE.to_bgra(), "at once");
    tick(&mut pipeline, 150);
    assert!(!pipeline.has_visual_animation(), "a short fade");
    show.set(false);
    frame(&mut pipeline);
    tick(&mut pipeline, 50);
    assert!(pipeline.has_visual_animation());
    tick(&mut pipeline, 150);
    assert!(!pipeline.has_visual_animation() && transitions(&pipeline).is_empty());
    // It still needs a reason to be animated.
    without_animation(|| show.set(true));
    frame(&mut pipeline);
    assert!(!pipeline.has_visual_animation());

    // Movement can be kept where it matters.
    let (show, mut pipeline) = start(false, false, arriving_with_motion);
    with_animation(linear(1000), || show.set(true));
    frame(&mut pipeline);
    tick(&mut pipeline, 200);
    assert!(pipeline.has_visual_animation(), "it has all of its time");
}

fn moved(on: bool) -> Box<dyn View> {
    Box::new(
        block(Color::RED)
            .scale_effect(if on { 2.0 } else { 1.0 })
            .offset(if on { 30.0 } else { 0.0 }, 0.0)
            .frame_width(if on { 100.0 } else { 50.0 }),
    )
}

fn faded(on: bool) -> Box<dyn View> {
    Box::new(block(if on { Color::RED } else { Color::BLUE }).opacity(if on { 1.0 } else { 0.5 }))
}

#[test]
fn modifiers_that_move_arrive_at_once_and_colors_still_fade() {
    crate::update_system_preferences(|preferences| preferences.reduces_motion = Some(true));
    let (on, mut pipeline) = start(false, false, moved);
    with_animation(linear(500), || on.set(true));
    let pixels = frame(&mut pipeline);
    assert!(!pipeline.has_visual_animation());
    assert!(pixels == frame(&mut start(true, false, moved).1));

    let (on, mut pipeline) = start(false, false, faded);
    with_animation(linear(500), || on.set(true));
    frame(&mut pipeline);
    assert!(pipeline.has_visual_animation());
}

/// The scene of an application above its window.
fn start_scene(body: fn(bool) -> Box<dyn View>) -> (State<bool>, RenderingPipeline) {
    #[derive(Clone)]
    struct Scene(Host<bool>);
    impl View for Scene {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(ComponentElement::new_with_builder(self.clone(), |scene| {
                Box::new(
                    Window::new("Scene", scene.0.clone())
                        .decorated(false)
                        .background_color(Color::BLACK)
                        .size(SIZE),
                )
            }))
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }
    let state = State::new(generate_state_id(), false);
    let mut pipeline = RenderingPipeline::new();
    let host = Host {
        state: state.clone(),
        body,
    };
    pipeline.set_root(Scene(host).create_element());
    pipeline.layout_initial();
    frame(&mut pipeline);
    (state, pipeline)
}

fn moved_with_motion(on: bool) -> Box<dyn View> {
    Box::new(VStack::new(vec![moved(on)]).reduce_motion(false))
}

#[test]
fn motion_that_never_ends_stops_when_the_system_asks_for_less() {
    let start_moving = |body| {
        crate::update_system_preferences(|preferences| preferences.reduces_motion = None);
        let (on, mut pipeline) = start_scene(body);
        with_animation(linear(500).repeat_forever(true), || on.set(true));
        frame(&mut pipeline);
        tick(&mut pipeline, 700);
        assert!(pipeline.has_visual_animation());
        crate::update_system_preferences(|preferences| preferences.reduces_motion = Some(true));
        pipeline.invalidate_descriptions();
        (frame(&mut pipeline), pipeline)
    };
    let (pixels, pipeline) = start_moving(moved);
    assert!(!pipeline.has_visual_animation());
    assert!(pixels == frame(&mut start(true, false, moved).1));
    // Not what fades, nor what is to move all the same.
    assert!(start_moving(faded).1.has_visual_animation());
    assert!(start_moving(moved_with_motion).1.has_visual_animation());
}

#[test]
fn what_is_on_its_way_arrives_when_the_system_asks_for_less() {
    let (show, mut pipeline) = start_scene(arriving);
    with_animation(linear(1000), || show.set(true));
    frame(&mut pipeline);
    tick(&mut pipeline, 100);
    assert!(pipeline.has_visual_animation());
    crate::update_system_preferences(|preferences| preferences.reduces_motion = Some(true));
    pipeline.invalidate_descriptions();
    let pixels = frame(&mut pipeline);
    assert!(!pipeline.has_visual_animation());
    assert!(pixels == frame(&mut start(true, false, arriving).1));
}

#[test]
fn another_change_of_the_system_leaves_motion_alone() {
    let (on, mut pipeline) = start_scene(moved);
    with_animation(linear(500).repeat_forever(true), || on.set(true));
    frame(&mut pipeline);
    tick(&mut pipeline, 700);
    crate::update_system_preferences(|preferences| preferences.languages = vec!["ja".into()]);
    pipeline.invalidate_descriptions();
    frame(&mut pipeline);
    assert!(pipeline.has_visual_animation());
}
