//! Views that are not there take no clicks and leave those below them alone.
use super::transition_tests::*;
use crate::{
    element::{ComponentElement, Element},
    event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, Shortcut},
    pipeline::RenderingPipeline,
    prelude::*,
    views::{Spacer, ZStack},
};
use alloc::boxed::Box;
use core::{any::Any, cell::Cell};

std::thread_local! {
    static BELOW: Cell<u32> = const { Cell::new(0) };
    static ABOVE: Cell<u32> = const { Cell::new(0) };
}

fn count(counter: &'static std::thread::LocalKey<Cell<u32>>) {
    counter.with(|clicks| clicks.set(clicks.get() + 1));
}

fn cover() -> impl View + Clone {
    Spacer::new()
        .frame(120.0, 120.0)
        .background(Color::WHITE)
        .on_click(|| count(&ABOVE))
}

/// The view as its own component, which stays when its content goes.
#[derive(Clone)]
struct Part(bool);

impl View for Part {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |part| {
            Box::new(part.0.then(cover))
        }))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn above_a_button<V: View + Clone>(above: V) -> Box<dyn View> {
    Box::new(
        ZStack::new((
            Spacer::new()
                .frame(50.0, 50.0)
                .background(Color::BLACK)
                .on_click(|| count(&BELOW)),
            above,
        ))
        .alignment(Alignment::TopLeading)
        .frame(120.0, 120.0),
    )
}

/// Clicks at (10, 10) and returns how often each view was clicked.
fn click(pipeline: &mut RenderingPipeline) -> (u32, u32) {
    BELOW.with(|clicks| clicks.set(0));
    ABOVE.with(|clicks| clicks.set(0));
    for event in [
        MouseEvent::Moved { x: 10.0, y: 10.0 },
        MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x: 10.0,
            y: 10.0,
            click_count: 1,
        },
        MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            x: 10.0,
            y: 10.0,
            click_count: 1,
        },
    ] {
        pipeline.handle_event(&Event::Mouse(event));
    }
    (BELOW.with(Cell::get), ABOVE.with(Cell::get))
}

fn comes_and_goes(name: &str, animated: bool, body: fn(bool) -> Box<dyn View>) {
    for first in [false, true] {
        let (state, mut pipeline) = start(first, false, body);
        for shown in [first, !first, first, !first, first] {
            if animated {
                with_animation(Animation::linear(MS(100)), || state.set(shown));
            } else {
                state.set(shown);
            }
            frame(&mut pipeline);
            let expected = if shown { (0, 1) } else { (1, 0) };
            assert_eq!(
                click(&mut pipeline),
                expected,
                "{name}, {first}, shown: {shown}"
            );
            pipeline.advance_visual_animations(MS(200));
            frame(&mut pipeline);
            let expected = if shown { (0, 1) } else { (1, 0) };
            assert_eq!(
                click(&mut pipeline),
                expected,
                "{name}, later, shown: {shown}"
            );
        }
    }
}

macro_rules! absent {
    ($($name:ident: |$shown:ident| $view:expr;)*) => {$(
        #[test]
        fn $name() {
            let body: fn(bool) -> Box<dyn View> = |$shown| above_a_button($view);
            comes_and_goes(stringify!($name), false, body);
            comes_and_goes(stringify!($name), true, body);
        }
    )*};
}

absent! {
    a_component: |shown| Part(shown);
    a_component_with_a_handler: |shown| Part(shown).on_event(|_| false);
    a_component_in_a_stack_with_a_handler: |shown| ZStack::new((Part(shown),)).on_event(|_| false);
    a_component_with_a_transition: |shown| Part(shown).transition(Transition::opacity());
    a_dimmed_component: |shown| Part(shown).opacity(0.5);
    an_optional_view: |shown| shown.then(cover);
    an_optional_view_with_a_transition: |shown| shown.then(cover).transition(Transition::opacity());
    a_transition_inside_the_option: |shown| shown.then(|| cover().transition(Transition::opacity()));
    a_modified_optional_view: |shown| shown.then(cover).opacity(0.5).padding(0.0);
    an_optional_view_with_a_handler: |shown| shown.then(cover).on_event(|_| false);
    an_optional_view_with_a_background: |shown| shown.then(cover).background(Color::BLACK);
    an_optional_view_in_a_stack: |shown| ZStack::new((shown.then(cover),));
    an_optional_view_in_a_stack_with_a_handler:
        |shown| ZStack::new((shown.then(cover),)).on_event(|_| false);
}

#[test]
fn an_absent_view_is_not_announced_and_has_no_shortcut() {
    let (state, mut pipeline) = start(true, false, |shown| {
        above_a_button(
            Part(shown)
                .on_shortcut(Shortcut::key(KeyCode::Char('s')), || {})
                .accessibility_label("Cover"),
        )
    });
    for (step, shown) in [true, false, true, false].into_iter().enumerate() {
        state.set(shown);
        frame(&mut pipeline);
        let tree = pipeline.accessibility_tree();
        let announced = tree
            .nodes
            .iter()
            .any(|node| node.properties.label == "Cover");
        assert_eq!(announced, shown, "step {step}");
        let (keycode, modifiers) = (KeyCode::Char('s'), KeyModifiers::empty());
        let taken =
            pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
        assert_eq!(taken, shown, "step {step}");
        pipeline.handle_event(&Event::Keyboard(KeyEvent::Released { keycode, modifiers }));
    }
}
