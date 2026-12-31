//! Which view a turn of the wheel or a touchpad gesture scrolls, and how far.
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
