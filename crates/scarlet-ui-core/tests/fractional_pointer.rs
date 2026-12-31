//! Parts of a pixel in pointer, wheel and touch input reach the views.
use scarlet_ui_core::{event::*, pipeline::RenderingPipeline, prelude::*};
use std::{cell::RefCell, rc::Rc};

type Places = Rc<RefCell<Vec<(f32, f32)>>>;

fn pipeline(view: impl View + Clone + 'static) -> RenderingPipeline {
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_root(
        Window::new("Fractions", view)
            .decorated(false)
            .shadow(false)
            .size(Size::new(200.0, 100.0))
            .create_element(),
    );
    pipeline.layout_initial();
    pipeline.render_for_present().unwrap();
    pipeline
}

fn recording(places: &Places, height: f32) -> impl View + Clone + 'static {
    let places = places.clone();
    Rectangle::new()
        .frame(100.0, height)
        .on_mouse_move(move |x, y| places.borrow_mut().push((x, y)))
}

fn move_to(pipeline: &mut RenderingPipeline, x: f32, y: f32) {
    pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x, y }));
}

fn wheel(pipeline: &mut RenderingPipeline, delta_x: f32, delta_y: f32) {
    pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
        delta_x,
        delta_y,
        x: 50.0,
        y: 50.0,
        phase: WheelPhase::Moved,
        source: ScrollSource::Trackpad,
    }));
}

#[test]
fn a_view_reaches_up_to_its_edge_but_not_onto_it() {
    let (left, right) = (Places::default(), Places::default());
    let mut pipeline = pipeline(HStack::new((
        recording(&left, 100.0),
        recording(&right, 100.0),
    )));
    for x in [99.5, 99.99, 100.0, 100.5] {
        move_to(&mut pipeline, x, 20.25);
    }
    let took = |places: &Places| {
        let mut places = places.take();
        places.dedup();
        places
    };
    assert_eq!(took(&left), [(99.5, 20.25), (99.99, 20.25)]);
    assert_eq!(took(&right), [(0.0, 20.25), (0.5, 20.25)]);
}

#[test]
fn a_slow_touchpad_moves_a_scroll_view_and_what_is_below_the_pointer() {
    let places = Places::default();
    let canvas = recording(&places, 1000.0);
    let mut pipeline = pipeline(ScrollView::new(canvas).vertical().wheel_scale(1.0));
    // None of these is a whole pixel, and the first one is mostly sideways.
    for (delta_x, delta_y) in [(-0.5, -0.125), (0.0, -0.25), (0.0, -0.5), (0.0, -0.5)] {
        wheel(&mut pipeline, delta_x, delta_y);
        pipeline.render_for_present().unwrap();
    }
    places.take();
    // The content is on whole pixels, but the parts have added up.
    move_to(&mut pipeline, 10.5, 20.5);
    assert_eq!(places.borrow().last(), Some(&(10.5, 21.5)));
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "a platform has to leave out")]
fn a_place_that_is_no_number_is_a_mistake_of_the_platform() {
    move_to(&mut pipeline(Rectangle::new()), f32::NAN, 0.0);
}
