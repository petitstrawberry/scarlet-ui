//! Which view a turn of the wheel or a touchpad gesture scrolls, and how far.
use core::time::Duration;
use scarlet_ui_core::views::ScrollViewRenderObject;
use scarlet_ui_core::vstack;
use scarlet_ui_core::{event::*, pipeline::RenderingPipeline, prelude::*};

fn wheel(delta: (f32, f32), y: f32, phase: WheelPhase, source: ScrollSource) -> Event {
    Event::Mouse(MouseEvent::Wheel {
        delta_x: delta.0,
        delta_y: delta.1,
        x: 50.0,
        y,
        phase,
        source,
    })
}

fn pipeline(view: impl View + Clone + 'static) -> RenderingPipeline {
    let mut pipeline = RenderingPipeline::new();
    let window = Window::new("Scrolling", view)
        .decorated(false)
        .shadow(false)
        .size(Size::new(100.0, 100.0));
    pipeline.set_root(window.create_element());
    pipeline.layout_initial();
    pipeline.render_for_present().unwrap();
    pipeline
}

fn offset<V: View + 'static>(pipeline: &RenderingPipeline, _: &ScrollView<V>) -> (f32, f32) {
    fn find<V: View + 'static>(element: &dyn Element) -> Option<(f32, f32)> {
        element
            .render_object()
            .and_then(|object| object.as_any().downcast_ref::<ScrollViewRenderObject<V>>())
            .map(|object| object.offset())
            .or_else(|| (element.children().iter()).find_map(|child| find::<V>(child.as_ref())))
    }
    find::<V>(pipeline.element_tree().root().unwrap()).unwrap()
}

/// A page that a gesture with these steps has scrolled.
fn scrolled_by(steps: &[(f32, f32)], source: ScrollSource) -> f32 {
    let view = ScrollView::new(Rectangle::new())
        .vertical()
        .content_size(100.0, 3000.0);
    let mut pipeline = pipeline(view.clone());
    pipeline.handle_event(&wheel((0.0, 0.0), 50.0, WheelPhase::Started, source));
    for step in steps {
        pipeline.handle_event(&wheel(*step, 50.0, WheelPhase::Moved, source));
    }
    offset(&pipeline, &view).1
}

#[test]
fn a_page_follows_a_gesture_that_becomes_a_little_diagonal() {
    let steps = [
        (0.0, -4.0),
        (-1.0, -6.0),
        (-3.0, -11.0),
        (-4.0, -10.0),
        (-2.0, -7.0),
        (-1.0, -3.0),
        (-1.0, -2.0),
        (0.0, -1.0),
    ];
    for source in [ScrollSource::Trackpad, ScrollSource::Unknown] {
        assert_eq!(scrolled_by(&steps, source), 44.0, "{source:?}");
    }
}

#[test]
fn a_page_follows_a_gesture_that_begins_a_little_diagonal() {
    for source in [ScrollSource::Trackpad, ScrollSource::Unknown] {
        // Nothing gets lost while the direction is not clear.
        assert_eq!(scrolled_by(&[(-1.0, -3.0); 30], source), 90.0, "{source:?}");
        assert_eq!(scrolled_by(&[(-2.0, -5.0); 30], source), 150.0);
        // One that goes sideways is not for this page.
        assert_eq!(scrolled_by(&[(-5.0, -2.0); 30], source), 0.0);
        assert_eq!(scrolled_by(&[(-5.0, -5.0); 30], source), 0.0);
    }
}

#[test]
fn a_page_that_cannot_move_owes_nothing_when_the_gesture_turns() {
    for source in [ScrollSource::Trackpad, ScrollSource::Unknown] {
        let mut steps = vec![(0.0, 9.0); 20];
        steps.push((0.0, -10.0));
        assert_eq!(scrolled_by(&steps, source), 10.0, "{source:?}");
    }
}

#[test]
fn a_sideways_gesture_scrolls_the_row_and_an_upward_one_the_page() {
    for source in [ScrollSource::Trackpad, ScrollSource::Unknown] {
        for (step, wanted) in [
            ((-5.0, -2.0), ((50.0, 0.0), (0.0, 0.0))),
            ((-2.0, -5.0), ((0.0, 0.0), (0.0, 50.0))),
        ] {
            let row = ScrollView::new(Rectangle::new())
                .horizontal()
                .content_size(1000.0, 60.0);
            let page = ScrollView::new(vstack![
                row.clone().frame(100.0, 60.0),
                Rectangle::new().frame(100.0, 800.0)
            ]);
            let mut pipeline = pipeline(page.clone());
            for _ in 0..10 {
                pipeline.handle_event(&wheel(step, 5.0, WheelPhase::Moved, source));
            }
            let moved = (offset(&pipeline, &row), offset(&pipeline, &page));
            assert_eq!(moved, wanted, "{source:?} {step:?}");
        }
    }
}

/// A list with 140 to scroll, below the top 60 of a page.
fn list_in_a_page() -> (ScrollView<Rectangle>, impl View + Clone + 'static) {
    let list = ScrollView::new(Rectangle::new()).content_size(100.0, 200.0);
    let content = vstack![
        Rectangle::new().frame(100.0, 60.0),
        list.clone().frame(100.0, 60.0),
        Rectangle::new().frame(100.0, 800.0)
    ];
    (list, content.spacing(0.0))
}

#[test]
fn a_page_keeps_scrolling_when_a_list_gets_below_the_pointer() {
    use WheelPhase::{Moved, Started};
    let cases = [
        // Notches of a wheel that turns slowly.
        (ScrollSource::Unknown, 250, [Moved, Moved]),
        (ScrollSource::Wheel, 250, [Moved, Moved]),
        // The platform says that the gesture goes on, so this is a late frame.
        (ScrollSource::Unknown, 600, [Started, Moved]),
    ];
    for (source, pause, [first, next]) in cases {
        let (list, content) = list_in_a_page();
        let page = ScrollView::new(content);
        let mut pipeline = pipeline(page.clone());
        pipeline.handle_event(&wheel((0.0, -40.0), 50.0, first, source));
        std::thread::sleep(std::time::Duration::from_millis(pause));
        let before = offset(&pipeline, &page).1;
        assert!(pipeline.handle_event(&wheel((0.0, -10.0), 50.0, next, source)));
        assert!(offset(&pipeline, &page).1 > before, "{source:?} {pause}");
        assert_eq!(offset(&pipeline, &list).1, 0.0, "{source:?} {pause}");
    }
}

#[test]
fn a_new_gesture_goes_to_what_is_below_the_pointer() {
    use WheelPhase::{Moved, Started};
    let cases = [
        (600, 50.0, Moved),
        // Those who move the pointer do not have to wait.
        (250, 56.0, Moved),
        (0, 50.0, Started),
    ];
    for (pause, y, next) in cases {
        let (list, content) = list_in_a_page();
        let page = ScrollView::new(content);
        let mut pipeline = pipeline(page.clone());
        let source = ScrollSource::Unknown;
        pipeline.handle_event(&wheel((0.0, -40.0), 50.0, Moved, source));
        std::thread::sleep(std::time::Duration::from_millis(pause));
        assert!(pipeline.handle_event(&wheel((0.0, -10.0), y, next, source)));
        assert_eq!(offset(&pipeline, &page).1, 40.0, "{pause} {y}");
        assert_eq!(offset(&pipeline, &list).1, 10.0, "{pause} {y}");
    }
}

/// Send a touchpad gesture with these steps.
fn swipe(pipeline: &mut RenderingPipeline, y: f32, steps: &[f32]) {
    let source = ScrollSource::Trackpad;
    pipeline.handle_event(&wheel((0.0, 0.0), y, WheelPhase::Started, source));
    for step in steps {
        pipeline.handle_event(&wheel((0.0, *step), y, WheelPhase::Moved, source));
    }
    pipeline.handle_event(&wheel((0.0, 0.0), y, WheelPhase::Ended, source));
}

#[test]
fn a_gesture_over_a_list_at_its_end_scrolls_the_page() {
    let (list, content) = list_in_a_page();
    let page = ScrollView::new(content);
    let mut pipeline = pipeline(page.clone());
    swipe(&mut pipeline, 80.0, &[-10.0; 20]);
    // The list keeps the gesture that brought it to its end.
    assert_eq!(offset(&pipeline, &list).1, 140.0);
    assert_eq!(offset(&pipeline, &page).1, 0.0);
    swipe(&mut pipeline, 80.0, &[-10.0; 2]);
    assert_eq!(offset(&pipeline, &list).1, 140.0);
    assert_eq!(offset(&pipeline, &page).1, 20.0);
    // The other way it can move again.
    swipe(&mut pipeline, 80.0, &[10.0; 3]);
    assert_eq!(offset(&pipeline, &list).1, 110.0);
    assert_eq!(offset(&pipeline, &page).1, 20.0);
}

#[test]
fn a_text_in_a_page_scrolls_before_the_page() {
    use scarlet_ui_core::state::StateId;
    use scarlet_ui_core::views::{TextSelection, TextViewScroll};
    let lines: String = (0..60).map(|line| format!("line {line}\n")).collect();
    let text = State::new(StateId::new(9001), lines);
    let selection = State::new(StateId::new(9002), TextSelection::collapsed(0));
    let scroll = State::new(StateId::new(9003), TextViewScroll::default());
    let page = ScrollView::new(
        vstack![
            TextView::new(text, selection)
                .scroll_state(scroll.clone())
                .frame(100.0, 60.0),
            Rectangle::new().frame(100.0, 800.0)
        ]
        .spacing(0.0),
    );
    let mut pipeline = pipeline(page.clone());
    swipe(&mut pipeline, 30.0, &[-10.0; 4]);
    assert_eq!(scroll.get().y, 40.0);
    assert_eq!(offset(&pipeline, &page).1, 0.0);
    // At its end it leaves the next gesture to the page.
    swipe(&mut pipeline, 30.0, &[-1000.0; 4]);
    assert_eq!(offset(&pipeline, &page).1, 0.0);
    let end = scroll.get().y;
    swipe(&mut pipeline, 30.0, &[-10.0; 2]);
    assert_eq!(scroll.get().y, end);
    assert_eq!(offset(&pipeline, &page).1, 20.0);
}

#[test]
fn content_is_shown_on_whole_pixels_and_no_distance_gets_lost() {
    fn content(element: &dyn Element) -> Option<Point> {
        let is_scroll_view = (element.render_object())
            .is_some_and(|object| object.as_any().is::<ScrollViewRenderObject<Rectangle>>());
        if is_scroll_view {
            return element.children().first().map(|child| child.position());
        }
        (element.children().iter()).find_map(|child| content(child.as_ref()))
    }
    for (scale, shown) in [
        (1000, [0.0, 1.0, 1.0, 2.0, 2.0]),
        (1250, [0.0, 0.8, 0.8, 1.6, 1.6]),
        (2000, [0.5, 1.0, 1.0, 1.5, 2.0]),
    ] {
        let view = ScrollView::new(Rectangle::new()).content_size(100.0, 1000.0);
        let mut pipeline = pipeline(view.clone());
        pipeline.set_scale_milli(scale);
        for (step, shown) in (1..).zip(shown) {
            let source = ScrollSource::Trackpad;
            pipeline.handle_event(&wheel((0.0, -0.375), 50.0, WheelPhase::Moved, source));
            let offset = offset(&pipeline, &view).1;
            assert_eq!(offset, step as f32 * 0.375);
            let place = content(pipeline.element_tree().root().unwrap()).unwrap();
            assert_eq!(place, Point::new(0.0, -shown), "{scale} {offset}");
        }
    }
}

#[test]
fn a_view_does_not_keep_a_gesture_whose_end_got_lost() {
    let (list, content) = list_in_a_page();
    let page = ScrollView::new(content);
    let mut pipeline = pipeline(page.clone());
    let source = ScrollSource::Trackpad;
    pipeline.handle_event(&wheel((0.0, 0.0), 80.0, WheelPhase::Started, source));
    pipeline.handle_event(&wheel((0.0, -200.0), 80.0, WheelPhase::Moved, source));
    assert_eq!(offset(&pipeline, &list).1, 140.0);
    swipe(&mut pipeline, 80.0, &[-10.0; 2]);
    assert_eq!(offset(&pipeline, &page).1, 20.0);
}

const NOTCH: f32 = 120.0;

/// Where the content of the only scroll view is shown.
fn shown(pipeline: &RenderingPipeline) -> f32 {
    fn content(element: &dyn Element) -> Option<Point> {
        let is_scroll_view = (element.render_object())
            .is_some_and(|object| object.as_any().is::<ScrollViewRenderObject<Rectangle>>());
        if is_scroll_view {
            return element.children().first().map(|child| child.position());
        }
        (element.children().iter()).find_map(|child| content(child.as_ref()))
    }
    -content(pipeline.element_tree().root().unwrap()).unwrap().y
}

fn long_page() -> (RenderingPipeline, ScrollView<Rectangle>) {
    let view = ScrollView::new(Rectangle::new()).content_size(100.0, 5000.0);
    (pipeline(view.clone()), view)
}

fn turn(pipeline: &mut RenderingPipeline, notches: f32) {
    let delta = (0.0, -NOTCH * notches);
    pipeline.handle_event(&wheel(
        delta,
        50.0,
        WheelPhase::Moved,
        ScrollSource::Notches,
    ));
}

/// The frames until everything stands still, and where the content is in each.
fn frames(pipeline: &mut RenderingPipeline) -> Vec<f32> {
    let mut places = vec![shown(pipeline)];
    while pipeline.has_active_animation() {
        pipeline.advance_animations(Duration::from_micros(16_667));
        places.push(shown(pipeline));
        assert!(places.len() < 60, "it comes to rest");
    }
    places
}

#[test]
fn a_notch_of_a_wheel_glides_to_where_it_goes() {
    let (mut pipeline, view) = long_page();
    turn(&mut pipeline, 1.0);
    assert_eq!(offset(&pipeline, &view).1, NOTCH);
    let places = frames(&mut pipeline);
    assert!(places[0] > 10.0 && places[0] < 60.0, "{places:?}");
    assert!(places.is_sorted(), "{places:?}");
    assert!(places[6] > 0.85 * NOTCH, "{places:?}");
    assert!(places.len() <= 13, "{places:?}");
    assert_eq!(places.last(), Some(&NOTCH));
    assert!(!pipeline.advance_animations(Duration::from_millis(16)));
}

#[test]
fn quick_notches_add_up_and_one_back_turns_at_once() {
    let (mut pipeline, view) = long_page();
    let mut last = 0.0;
    for count in 1..=5 {
        turn(&mut pipeline, 1.0);
        assert_eq!(offset(&pipeline, &view).1, NOTCH * count as f32);
        assert!(shown(&pipeline) > last, "each shows at once");
        pipeline.advance_animations(Duration::from_millis(30));
        last = shown(&pipeline);
    }
    turn(&mut pipeline, -1.0);
    assert!(shown(&pipeline) < last, "it turned");
    let places = frames(&mut pipeline);
    assert!(places.iter().rev().is_sorted(), "{places:?}");
    assert_eq!(places.last(), Some(&shown(&pipeline)));

    // One there and one back ends where it began, however quick.
    let (mut pipeline, _) = long_page();
    turn(&mut pipeline, 3.0);
    frames(&mut pipeline);
    turn(&mut pipeline, 1.0);
    turn(&mut pipeline, -1.0);
    assert_eq!(frames(&mut pipeline).last(), Some(&(3.0 * NOTCH)));

    let (mut pipeline, _) = long_page();
    for _ in 0..5 {
        turn(&mut pipeline, 1.0);
        pipeline.advance_animations(Duration::from_millis(30));
    }
    assert_eq!(frames(&mut pipeline).last(), Some(&(5.0 * NOTCH)));
}

#[test]
fn precise_devices_and_parts_of_a_notch_are_never_eased() {
    for (delta, source) in [
        (-120.0, ScrollSource::Unknown),
        (-120.0, ScrollSource::Trackpad),
        (-120.5, ScrollSource::Wheel),
    ] {
        let (mut pipeline, view) = long_page();
        pipeline.handle_event(&wheel((0.0, delta), 50.0, WheelPhase::Moved, source));
        assert!(!pipeline.has_active_animation());
        assert_eq!(shown(&pipeline), offset(&pipeline, &view).1.round());
    }
    // On the way of a notch, a touchpad still moves the content by what it says.
    let (mut pipeline, _) = long_page();
    turn(&mut pipeline, 1.0);
    let before = shown(&pipeline);
    let source = ScrollSource::Trackpad;
    pipeline.handle_event(&wheel((0.0, -7.0), 50.0, WheelPhase::Moved, source));
    assert_eq!(shown(&pipeline), before + 7.0);
    assert_eq!(frames(&mut pipeline).last(), Some(&(NOTCH + 7.0)));
}

#[test]
fn a_notch_goes_as_far_in_a_page_as_in_a_text_and_so_do_its_parts() {
    use scarlet_ui_core::state::generate_state_id;
    let (mut in_a_page, page) = long_page();
    let text = State::new(generate_state_id(), "Line\n".repeat(200));
    let scroll = State::new(generate_state_id(), TextViewScroll::default());
    let selection = State::new(generate_state_id(), TextSelection::default());
    let mut in_a_text = pipeline(TextView::new(text, selection).scroll_state(scroll.clone()));
    let mut turn = |notches: f32| {
        let delta = (0.0, -WHEEL_LINE * notches);
        let event = wheel(delta, 50.0, WheelPhase::Moved, ScrollSource::Wheel);
        in_a_page.handle_event(&event);
        in_a_text.handle_event(&event);
        let is_gliding = in_a_page.has_active_animation();
        frames(&mut in_a_page);
        assert_eq!(scroll.get().y, offset(&in_a_page, &page).1);
        (scroll.get().y, is_gliding)
    };
    assert_eq!(turn(1.0), (60.0, true));
    for part in 1..=8 {
        assert_eq!(turn(0.125), (60.0 + 7.5 * part as f32, false));
    }
    assert_eq!(turn(-2.0), (0.0, true));
}

#[test]
fn a_page_jumps_by_notches_if_motion_is_to_be_reduced() {
    let view = ScrollView::new(Rectangle::new()).content_size(100.0, 5000.0);
    let mut pipeline = pipeline(view.environment::<ReduceMotion>(true));
    turn(&mut pipeline, 1.0);
    assert_eq!(shown(&pipeline), NOTCH);
    assert!(!pipeline.has_active_animation());
}

#[test]
fn keys_and_the_end_of_a_page_work_during_a_glide() {
    let (mut pipeline, view) = long_page();
    turn(&mut pipeline, 1.0);
    let key = |keycode| {
        Event::Keyboard(KeyEvent::Pressed {
            keycode,
            modifiers: Default::default(),
        })
    };
    if pipeline.handle_event(&key(KeyCode::PageDown)) {
        assert_eq!(offset(&pipeline, &view).1, NOTCH + 90.0);
        assert_eq!(shown(&pipeline), NOTCH + 90.0, "a key goes there at once");
    } else {
        panic!("no view took the key");
    }
    turn(&mut pipeline, 100.0);
    let places = frames(&mut pipeline);
    assert!(places.is_sorted());
    assert_eq!(places.last(), Some(&4900.0));
    turn(&mut pipeline, 1.0);
    assert!(!pipeline.has_active_animation(), "nothing is left to do");
    assert_eq!(shown(&pipeline), 4900.0);
}

#[test]
fn a_window_that_is_not_shown_is_where_the_wheel_sent_it() {
    let (mut pipeline, _) = long_page();
    turn(&mut pipeline, 2.0);
    pipeline.cancel_animations();
    assert!(!pipeline.has_active_animation());
    assert_eq!(shown(&pipeline), 2.0 * NOTCH);
}

#[test]
fn notches_reach_the_page_after_the_end_of_a_list_in_it() {
    let (list, content) = list_in_a_page();
    let page = ScrollView::new(content);
    let mut pipeline = pipeline(page.clone());
    // The list has 140 to go, and keeps the gesture until there is a pause.
    let source = ScrollSource::Notches;
    for phase in [WheelPhase::Started, WheelPhase::Moved] {
        pipeline.handle_event(&wheel((0.0, -NOTCH), 80.0, phase, source));
    }
    assert_eq!(offset(&pipeline, &list).1, 140.0);
    assert_eq!(offset(&pipeline, &page).1, 0.0);
    pipeline.handle_event(&wheel((0.0, -NOTCH), 80.0, WheelPhase::Started, source));
    assert_eq!(offset(&pipeline, &page).1, NOTCH);
    while pipeline.has_active_animation() {
        pipeline.advance_animations(Duration::from_millis(16));
    }
    assert_eq!(offset(&pipeline, &list).1, 140.0);
}

#[test]
fn a_press_holds_the_page_that_glides() {
    use scarlet_ui_core::state::StateId;
    fn button(element: &dyn Element, y: f32) -> Option<f32> {
        let y = y + element.position().y;
        if element.bounds().size == Size::new(100.0, 40.0) {
            return Some(y);
        }
        (element.children().iter()).find_map(|child| button(child.as_ref(), y))
    }
    let place = |pipeline: &RenderingPipeline| {
        button(pipeline.element_tree().root().unwrap(), 0.0).unwrap()
    };
    let clicks = State::new(StateId::new(9010), 0);
    let clicked = clicks.clone();
    let press_me = Button::new("Press").on_click(move || clicked.set(clicked.get() + 1));
    let page = ScrollView::new(
        vstack![
            Rectangle::new().frame(100.0, 100.0),
            press_me.frame(100.0, 40.0),
            Rectangle::new().frame(100.0, 800.0)
        ]
        .spacing(0.0),
    );
    let mut pipeline = pipeline(page.clone());
    turn(&mut pipeline, 1.0);
    pipeline.advance_animations(Duration::from_millis(16));
    let before = place(&pipeline);
    let (button, click_count, x, y) = (MouseButton::Left, 1, 50.0, before + 20.0);
    pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
        button,
        click_count,
        x,
        y,
    }));
    for _ in 0..20 {
        pipeline.advance_animations(Duration::from_millis(16));
    }
    assert_eq!(place(&pipeline), before, "it is held");
    assert_eq!(offset(&pipeline, &page).1, 100.0 - before);
    assert!(!pipeline.has_active_animation());
    pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonReleased {
        button,
        click_count,
        x,
        y,
    }));
    assert_eq!(clicks.get(), 1, "the press reaches what it was on");
}
