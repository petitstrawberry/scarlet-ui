//! How buttons and toggles look and act, with styles of the application and
//! without.
use scarlet_ui_core::{
    event::*,
    generate_state_id,
    prelude::*,
    renderer::PaintCommand,
    views::{ButtonRenderObject, ToggleRenderObject},
};
use std::fmt::Write;
use std::time::Duration;

fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

/// Write down what was drawn, without where a font puts the text.
fn write_down(out: &mut String, commands: &[PaintCommand]) {
    for command in commands {
        match command {
            PaintCommand::DrawText {
                text,
                color,
                font_size_px,
                ..
            } => writeln!(out, "  DrawText {text:?} {color:?} {font_size_px}").unwrap(),
            PaintCommand::DrawTransformed { transform, list } => {
                writeln!(out, "  through {transform:?}").unwrap();
                write_down(out, list.context().commands());
            }
            command => writeln!(out, "  {command:?}").unwrap(),
        }
    }
}

fn record(out: &mut String, name: &str, element: &mut dyn Element) {
    element.advance_visual_animation(Duration::from_secs(2));
    let mut ctx = PaintContext::new();
    let object = element.render_object().expect("it draws itself");
    object.paint(&mut ctx, Point::ZERO);
    object.paint_overlay(&mut ctx, Point::ZERO);
    writeln!(out, "{name}").unwrap();
    write_down(out, ctx.commands());
}

/// Take an element through all that the pointer and the keys do to its look.
fn record_states(out: &mut String, name: &str, element: &mut dyn Element) {
    let mut act = |what: &str, change: &mut dyn FnMut(&mut dyn Element)| {
        change(element);
        record(out, &format!("{name}, {what}"), element);
    };
    let (x, y) = (5.0, 5.0);
    let button = MouseButton::Left;
    let mouse = |element: &mut dyn Element, event| {
        element.handle_event(&Event::Mouse(event), Phase::Target);
    };
    act("at rest", &mut |_| {});
    act("hovered", &mut |element| {
        mouse(element, MouseEvent::Entered { x, y })
    });
    act("held", &mut |element| {
        let click_count = 1;
        mouse(
            element,
            MouseEvent::ButtonPressed {
                button,
                x,
                y,
                click_count,
            },
        )
    });
    act("focused", &mut |element| {
        mouse(element, MouseEvent::Exited { x, y });
        element.handle_event(&Event::Focus(FocusEvent::Gained), Phase::Target);
        element.show_focus_ring(true);
    });
}

#[test]
fn plain_buttons_and_toggles_draw_what_they_always_did() {
    let mut out = String::new();
    let red = Button::new("Red").background_color(Color::RED);
    for (name, button) in [
        ("button", Button::new("Plain")),
        ("icon", Button::icon_only(Icon::Settings)),
        (
            "colored",
            red.clone().text_color(Color::WHITE).font_size(20.0),
        ),
        ("header", Button::new("Header").header_style()),
        ("disabled", Button::new("Plain").enabled(false)),
        ("disabled, colored", red.enabled(false)),
    ] {
        let mut element = button.create_element();
        element.layout(LayoutConstraints::tight(120.0, 40.0));
        assert!(element.children().is_empty());
        let object = element.render_object().unwrap().as_any();
        assert!(object.is::<ButtonRenderObject>());
        record_states(&mut out, name, element.as_mut());
    }
    for (name, toggle) in [
        ("off", Toggle::new(state(false))),
        ("on", Toggle::new(state(true))),
        ("on, disabled", Toggle::new(state(true)).enabled(false)),
    ] {
        let mut element = toggle.create_element();
        element.layout(LayoutConstraints::unconstrained());
        assert!(element.children().is_empty());
        let object = element.render_object().unwrap().as_any();
        assert!(object.is::<ToggleRenderObject>());
        record_states(&mut out, name, element.as_mut());
    }
    // To write it anew after a wanted change.
    if std::env::var_os("WRITE_GOLDEN").is_some() {
        std::fs::write("tests/golden/plain_controls.txt", &out).unwrap();
    }
    let golden = include_str!("golden/plain_controls.txt");
    for (now, before) in out.lines().zip(golden.lines()) {
        assert_eq!(now, before);
    }
    assert_eq!(out.lines().count(), golden.lines().count());
}
