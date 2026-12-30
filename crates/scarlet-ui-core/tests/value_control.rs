//! What input does to a `ValueControl`, through the whole pipeline.
use scarlet_ui_core::accessibility::{
    AccessibilityAction, AccessibilityActionRequest, AccessibilityActions, AccessibilityNode,
};
use scarlet_ui_core::{
    StepValue, event::*, generate_state_id, pipeline::RenderingPipeline, prelude::*,
    renderer::PresentedFrame,
};
use std::cell::{Cell, RefCell};
use std::ops::RangeInclusive;
use std::rc::Rc;

fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

/// A window of 200 by 200 with the view in its corner.
struct Host {
    pipeline: RenderingPipeline,
    shift: bool,
    /// How many pixels the last frame presented.
    damaged: u32,
}

impl Host {
    fn new(view: impl View + Clone + 'static) -> Self {
        let corner = VStack::new((HStack::new((view, Spacer::new())), Spacer::new()));
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("Test", corner.spacing(0.0))
                .decorated(false)
                .shadow(false)
                .size(Size::new(200.0, 200.0))
                .create_element(),
        );
        pipeline.layout_initial();
        let mut host = Self {
            pipeline,
            shift: false,
            damaged: 0,
        };
        host.frame();
        host.frame();
        host
    }

    fn frame(&mut self) {
        self.damaged = match self.pipeline.render_for_present().unwrap() {
            PresentedFrame::Cpu { damage, .. } => damage.map_or(u32::MAX, |damage| {
                damage
                    .iter()
                    .map(|(_, _, width, height)| width * height)
                    .sum()
            }),
            _ => 0,
        };
    }

    fn send(&mut self, event: Event) -> bool {
        let used = self.pipeline.handle_event(&event);
        self.frame();
        used
    }

    fn move_to(&mut self, x: f32, y: f32) {
        self.send(Event::Mouse(MouseEvent::Moved { x, y }));
    }

    fn press(&mut self, x: f32, y: f32, click_count: u8) {
        self.move_to(x, y);
        self.send(Event::Mouse(MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x,
            y,
            click_count,
        }));
    }

    fn release(&mut self, x: f32, y: f32) {
        self.send(Event::Mouse(MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            x,
            y,
            click_count: 1,
        }));
    }

    fn click(&mut self, x: f32, y: f32) {
        self.press(x, y, 1);
        self.release(x, y);
    }

    fn touch(&mut self, time: u64, phase: TouchPhase, x: f32, y: f32) {
        let ns = time * 1_000_000;
        let change = TouchChange::new(0, time, ns, 1, phase, x, y, None, None);
        self.send(Event::TouchFrame(TouchFrame::new(
            0,
            time,
            ns,
            vec![change],
        )));
    }

    fn tap(&mut self, time: u64, x: f32, y: f32) {
        self.touch(time, TouchPhase::Down, x, y);
        self.touch(time + 30, TouchPhase::Up, x, y);
    }

    fn modifiers(&self) -> KeyModifiers {
        KeyModifiers {
            shift: self.shift,
            ..KeyModifiers::empty()
        }
    }

    /// Hold Shift down or let it go, as a platform reports it.
    fn shift(&mut self, shift: bool) {
        self.shift = shift;
        let modifiers = self.modifiers();
        self.send(Event::ModifiersChanged(modifiers));
    }

    fn key(&mut self, keycode: KeyCode) -> bool {
        let modifiers = self.modifiers();
        let used = self.send(Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
        self.send(Event::Keyboard(KeyEvent::Released { keycode, modifiers }));
        used
    }

    fn slider(&self) -> AccessibilityNode {
        let tree = self.pipeline.accessibility_tree();
        let mut sliders =
            (tree.nodes.iter()).filter(|node| node.properties.role == AccessibilityRole::Slider);
        let slider = sliders.next().expect("a slider").clone();
        assert!(sliders.next().is_none());
        slider
    }

    fn act(&mut self, action: AccessibilityAction) -> bool {
        let request = AccessibilityActionRequest::new(self.slider().id, action);
        let used = self.pipeline.perform_accessibility_action(&request);
        self.frame();
        used
    }
}

#[derive(Clone)]
struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    fn new() -> Self {
        Self(Rc::default())
    }

    #[track_caller]
    fn expect(&self, expected: &[&str]) {
        assert_eq!(self.0.take(), expected);
    }
}

/// A control of 40 by 40 whose range is 100 pixels long, with a log of its
/// callbacks.
fn knob<T: StepValue + std::fmt::Debug>(
    value: &State<T>,
    range: RangeInclusive<T>,
) -> (ValueControl<T>, Log) {
    let log = Log::new();
    let (changes, edits) = (log.0.clone(), log.0.clone());
    let control = ValueControl::new(value.clone(), range)
        .drag(DragMapping::vertical(100.0))
        .on_change(move |value| changes.borrow_mut().push(format!("{value:?}")))
        .on_edit(move |phase| edits.borrow_mut().push(format!("{phase:?}")))
        .content(|state| {
            let shown = (state.fraction as f32, state.dragging, state.focused);
            Drawing::of(shown, |ctx, size, &(fraction, dragging, focused)| {
                let level = |on: bool| if on { 1.0 } else { 0.0 };
                let color = Color::rgba_f32(fraction, level(dragging), level(focused), 1.0);
                ctx.fill_rect(Rect::new(Point::ZERO, size), color);
            })
            .frame(40.0, 40.0)
        });
    (control, log)
}

#[test]
fn a_drag_counts_from_where_it_began() {
    let value = state(0.4_f64);
    let (control, log) = knob(&value, 0.0..=1.0);
    let mut host = Host::new(control);
    host.press(10.0, 30.0, 1);
    log.expect(&["Started"]);
    host.move_to(12.0, 20.0);
    log.expect(&["0.5"]);
    // Sideways, and beyond the control.
    host.move_to(150.0, 20.0);
    log.expect(&[]);
    host.move_to(150.0, -500.0);
    host.move_to(150.0, 500.0);
    log.expect(&["1.0", "0.0"]);
    // Where it began is what it began with, without rounding.
    host.move_to(10.0, 30.0);
    log.expect(&["0.4"]);
    host.move_to(10.0, 20.0);
    host.release(10.0, 20.0);
    log.expect(&["0.5", "Ended"]);
    host.move_to(10.0, 5.0);
    log.expect(&[]);
    assert_eq!(value.get(), 0.5);
}

#[test]
fn a_press_that_does_not_move_writes_nothing() {
    // Shown at the upper end.
    let value = state(3.7_f32);
    let (control, log) = knob(&value, 0.0..=1.0);
    let mut host = Host::new(control);
    host.click(10.0, 10.0);
    log.expect(&["Started", "Ended"]);
    host.press(10.0, 10.0, 1);
    host.move_to(10.0, 0.0);
    host.release(10.0, 0.0);
    log.expect(&["Started", "Ended"]);
    assert_eq!(value.get(), 3.7);
}

#[test]
fn a_drag_does_not_go_back_to_a_value_that_the_range_does_not_allow() {
    for (before, end) in [(3.7, "1.0"), (-2.0, "0.0"), (f64::NAN, "0.0")] {
        let value = state(before);
        let (control, log) = knob(&value, 0.0..=1.0);
        let mut host = Host::new(control);
        host.press(10.0, 30.0, 1);
        // Beyond the end where it is shown, then away from there and back.
        let away = if end == "1.0" { 1.0 } else { -1.0 };
        host.move_to(10.0, 30.0 - away * 10.0);
        log.expect(&["Started"]);
        host.move_to(10.0, 30.0 + away * 100.0);
        host.move_to(10.0, 30.0);
        let other = if end == "1.0" { "0.0" } else { "1.0" };
        log.expect(&[other, end]);
        // What a cancelled drag brings back is what was there.
        host.key(KeyCode::Escape);
        assert!(value.get() == before || before.is_nan() && value.get().is_nan());
    }
}

#[test]
fn shift_makes_a_drag_ten_times_finer_from_where_the_pointer_is() {
    let value = state(0.0_f64);
    let (control, _) = knob(&value, 0.0..=1.0);
    let mut host = Host::new(control.clone());
    let near = |expected: f64| assert!((value.get() - expected).abs() < 1e-6, "{}", value.get());
    host.press(10.0, 30.0, 1);
    host.move_to(10.0, 10.0);
    near(0.2);
    host.shift(true);
    near(0.2);
    host.move_to(10.0, 0.0);
    near(0.21);
    host.shift(false);
    near(0.21);
    host.move_to(10.0, 10.0);
    near(0.11);
    host.release(10.0, 10.0);

    let mut host = Host::new(control.drag(DragMapping::horizontal(100.0).fine(1.0)));
    host.shift(true);
    host.press(10.0, 30.0, 1);
    host.move_to(20.0, 0.0);
    near(0.21);
}

#[test]
fn a_track_puts_the_value_where_the_pointer_is() {
    let value = state(0.0_f64);
    let (control, log) = knob(&value, 0.0..=1.0);
    let vertical = control.clone().drag(DragMapping::vertical_track(10.0, 5.0));
    let mut host = Host::new(vertical);
    // 25 pixels are left between the ends.
    host.press(20.0, 25.0, 1);
    log.expect(&["Started", "0.4"]);
    host.move_to(20.0, 3.0);
    host.move_to(20.0, 39.0);
    host.release(20.0, 39.0);
    log.expect(&["1.0", "0.0", "Ended"]);
    // With a finger it takes a tap or a drag, so that what is around scrolls.
    host.touch(1000, TouchPhase::Down, 20.0, 25.0);
    log.expect(&[]);
    host.touch(1030, TouchPhase::Up, 20.0, 25.0);
    log.expect(&["Started", "0.4", "Ended"]);

    let horizontal = control.drag(DragMapping::horizontal_track(10.0, 5.0));
    let mut host = Host::new(horizontal.clone());
    host.press(25.0, 5.0, 1);
    log.expect(&["Started", "0.6"]);
    host.release(25.0, 5.0);
    log.expect(&["Ended"]);

    // No room between the ends.
    let mut host = Host::new(horizontal.drag(DragMapping::horizontal_track(30.0, 15.0)));
    host.press(7.0, 5.0, 1);
    host.move_to(14.0, 5.0);
    host.release(14.0, 5.0);
    log.expect(&["Started", "Ended"]);
    assert_eq!(value.get(), 0.6);
}

#[test]
fn a_double_click_resets_and_the_rest_of_the_press_does_nothing() {
    let value = state(0.4_f64);
    let (control, log) = knob(&value, 0.0..=1.0);
    let mut host = Host::new(control.clone().reset_to(0.5));
    host.click(10.0, 10.0);
    host.press(10.0, 10.0, 2);
    host.move_to(10.0, 90.0);
    host.release(10.0, 90.0);
    log.expect(&["Started", "Ended", "Started", "0.5", "Ended"]);

    // It can be taken back until the button comes up.
    value.set(0.4);
    host.press(10.0, 10.0, 2);
    assert_eq!(value.get(), 0.5);
    assert!(host.key(KeyCode::Escape));
    host.release(10.0, 10.0);
    log.expect(&["Started", "0.5", "0.4", "Cancelled"]);
    value.set(0.5);
    host.press(10.0, 10.0, 2);
    host.key(KeyCode::Escape);
    host.release(10.0, 10.0);
    log.expect(&["Started", "Cancelled"]);
    value.set(0.4);

    // Without anything to reset to, the second press drags like the first.
    let mut host = Host::new(control.clone());
    host.press(10.0, 10.0, 2);
    host.move_to(10.0, 20.0);
    host.release(10.0, 20.0);
    log.expect(&["Started", "0.30000000000000004", "Ended"]);

    let resets = Rc::new(Cell::new(0));
    let count = resets.clone();
    let counted = control.reset_with(move || count.set(count.get() + 1));
    let mut host = Host::new(counted);
    host.press(10.0, 10.0, 2);
    host.release(10.0, 10.0);
    assert_eq!(resets.get(), 1);
    log.expect(&["Started", "Ended"]);
}

#[test]
fn a_finger_drags_and_taps_twice_to_reset() {
    let value = state(0.4_f64);
    let clicks = Rc::new(Cell::new(0));
    let (control, log) = knob(&value, 0.0..=1.0);
    let count = clicks.clone();
    let mut host = Host::new(
        control
            .reset_to(0.5)
            .on_click(move || count.set(count.get() + 1)),
    );
    host.touch(1, TouchPhase::Down, 10.0, 30.0);
    host.touch(20, TouchPhase::Move, 10.0, 10.0);
    log.expect(&["Started", "0.6000000000000001"]);
    host.touch(40, TouchPhase::Up, 10.0, 10.0);
    log.expect(&["Ended"]);

    host.tap(1000, 10.0, 10.0);
    log.expect(&[]);
    host.tap(1100, 10.0, 10.0);
    log.expect(&["Started", "0.5", "Ended"]);
    assert_eq!(clicks.get(), 0);
}

#[test]
fn a_page_scrolls_with_the_wheel_and_with_a_finger_that_moves_the_other_way() {
    let value = state(0.4_f64);
    let (control, log) = knob(&value, 0.0..=1.0);
    let wide = Rectangle::new().frame(900.0, 900.0);
    let content = VStack::new((control, wide)).spacing(0.0);
    let content = content.alignment(Alignment::Leading);
    let page = ScrollView::new(content).both_axes();
    let mut host = Host::new(page);
    let place = |host: &Host| host.slider().bounds.origin;
    let wheel = Event::Mouse(MouseEvent::Wheel {
        delta_x: 0.0,
        delta_y: -1.0,
        x: 10.0,
        y: 10.0,
        phase: WheelPhase::Moved,
        source: ScrollSource::Trackpad,
    });
    assert_eq!(place(&host), Point::ZERO);
    host.move_to(10.0, 10.0);
    host.send(wheel.clone());
    let scrolled = place(&host).y;
    assert!(scrolled < 0.0);

    // Also while the mouse holds the control, which counts on as before.
    host.press(10.0, 10.0, 1);
    host.move_to(10.0, 5.0);
    host.send(wheel);
    assert!(place(&host).y < scrolled);
    host.move_to(10.0, 0.0);
    host.release(10.0, 0.0);
    log.expect(&["Started", "0.45", "0.5", "Ended"]);

    let before = place(&host);
    host.touch(1, TouchPhase::Down, 30.0, 15.0);
    host.touch(20, TouchPhase::Move, 31.0, 5.0);
    host.touch(40, TouchPhase::Up, 31.0, 5.0);
    log.expect(&["Started", "0.6", "Ended"]);
    assert_eq!(place(&host), before);
    host.touch(1001, TouchPhase::Down, 35.0, 5.0);
    host.touch(1020, TouchPhase::Move, 10.0, 6.0);
    host.touch(1040, TouchPhase::Up, 10.0, 6.0);
    log.expect(&[]);
    assert!(place(&host).x < before.x);
}

#[test]
fn a_drag_that_is_cancelled_brings_the_old_value_back() {
    let value = state(0.123_f64);
    let (control, log) = knob(&value, 0.0..=1.0);
    let mut host = Host::new(control.clone());
    host.press(10.0, 30.0, 1);
    host.move_to(10.0, 0.0);
    log.0.take();
    assert!(host.key(KeyCode::Escape));
    log.expect(&["0.123", "Cancelled"]);
    host.move_to(10.0, 20.0);
    host.release(10.0, 20.0);
    log.expect(&[]);

    // Nothing was written, so there is nothing to bring back.
    host.press(10.0, 30.0, 1);
    host.send(Event::Mouse(MouseEvent::ButtonCancelled {
        button: MouseButton::Left,
        x: 10.0,
        y: 30.0,
    }));
    log.expect(&["Started", "Cancelled"]);

    let kept = state(String::from("0.1230"));
    let (field, other) = (kept.clone(), kept.clone());
    let saving = control
        .set_with(move |value| other.set(value.to_string()))
        .restoring(move || {
            let (field, before) = (field.clone(), field.get());
            move || field.set(before)
        });
    let mut host = Host::new(saving);
    host.press(10.0, 30.0, 1);
    host.move_to(10.0, -200.0);
    assert_eq!(kept.get(), "1");
    host.key(KeyCode::Escape);
    assert_eq!(kept.get(), "0.1230");
    log.expect(&["Started", "1.0", "Cancelled"]);
}

#[test]
fn keys_step_and_go_to_the_ends() {
    let value = state(0.5_f64);
    let (control, log) = knob(&value, 0.0..=1.0);
    let mut host = Host::new(control.clone().step(0.02));
    assert!(host.key(KeyCode::Tab));
    let mut press = |key, shift, expected: f64| {
        host.shift(shift);
        assert!(host.key(key));
        assert!((value.get() - expected).abs() < 1e-9, "{}", value.get());
    };
    press(KeyCode::Up, false, 0.52);
    press(KeyCode::Right, false, 0.54);
    press(KeyCode::Down, false, 0.52);
    press(KeyCode::Left, true, 0.518);
    press(KeyCode::PageUp, false, 0.718);
    press(KeyCode::PageDown, false, 0.518);
    log.0.take();
    press(KeyCode::End, false, 1.0);
    log.expect(&["Started", "1.0", "Ended"]);
    // It is there already.
    press(KeyCode::Up, false, 1.0);
    log.expect(&[]);
    press(KeyCode::Home, false, 0.0);
    log.expect(&["Started", "0.0", "Ended"]);
    for key in [KeyCode::Space, KeyCode::Enter, KeyCode::F(5)] {
        assert!(!host.key(key));
    }

    let steps = [
        (control.clone(), 0.51, 0.501),
        (control.clone().fine_step(0.05), 0.51, 0.55),
        (control.clone().snap(0.25), 0.75, 0.75),
    ];
    for (control, coarse, fine) in steps {
        let mut host = Host::new(control);
        host.key(KeyCode::Tab);
        for (shift, expected) in [(false, coarse), (true, fine)] {
            value.set(0.5);
            host.shift(shift);
            host.key(KeyCode::Up);
            assert!((value.get() - expected).abs() < 1e-9, "{}", value.get());
        }
    }
}

#[test]
fn keys_that_are_not_for_the_control_go_on() {
    let value = state(0.5_f64);
    let (control, log) = knob(&value, 0.0..=1.0);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let keys = seen.clone();
    let around = VStack::new((control,)).on_key(move |event| {
        if let KeyEvent::Pressed { keycode, .. } = event {
            keys.borrow_mut().push(keycode);
        }
        true
    });
    let mut host = Host::new(around);
    host.click(10.0, 10.0);
    log.0.take();
    host.key(KeyCode::Up);
    host.key(KeyCode::Space);
    host.key(KeyCode::Enter);
    host.send(Event::Keyboard(KeyEvent::Pressed {
        keycode: KeyCode::Up,
        modifiers: KeyModifiers {
            control: true,
            ..KeyModifiers::empty()
        },
    }));
    assert_eq!(
        *seen.borrow(),
        [KeyCode::Space, KeyCode::Enter, KeyCode::Up]
    );
    log.expect(&["Started", "0.51", "Ended"]);
}

#[test]
fn an_application_chooses_what_a_key_does() {
    let value = state(0.5_f64);
    let (control, log) = knob(&value, 0.0..=1.0);
    let mut host = Host::new(control.reset_to(0.25).map_key(|key, modifiers, value| {
        Some(match key {
            KeyCode::Up if modifiers.shift => ValueKey::Set(value * 100.0),
            KeyCode::Up => ValueKey::Set(value + 0.1),
            KeyCode::Home => ValueKey::Reset,
            KeyCode::End => ValueKey::Ignore,
            _ => return None,
        })
    }));
    host.key(KeyCode::Tab);
    host.key(KeyCode::Up);
    host.key(KeyCode::Home);
    host.shift(true);
    host.key(KeyCode::Up);
    host.shift(false);
    assert!(host.key(KeyCode::End));
    host.key(KeyCode::Down);
    log.expect(&[
        "Started", "0.6", "Ended", "Started", "0.25", "Ended", "Started", "1.0", "Ended",
        "Started", "0.99", "Ended",
    ]);
    assert!(host.act(AccessibilityAction::Decrement));
    assert!(host.act(AccessibilityAction::Increment));
    log.expect(&["Started", "0.98", "Ended", "Started", "1.0", "Ended"]);
}

#[test]
fn keys_wait_while_the_pointer_holds_the_control() {
    let value = state(0.5_f64);
    let (control, log) = knob(&value, 0.0..=1.0);
    let mut host = Host::new(control);
    host.press(10.0, 30.0, 1);
    assert!(host.key(KeyCode::Up));
    host.release(10.0, 30.0);
    log.expect(&["Started", "Ended"]);
}

#[test]
fn whole_numbers_and_steps_end_at_the_ends() {
    let value = state(250_u8);
    let (control, _) = knob(&value, 0..=255);
    let mut host = Host::new(control);
    host.key(KeyCode::Tab);
    host.key(KeyCode::Up);
    assert_eq!(value.get(), 251);
    host.key(KeyCode::PageUp);
    assert_eq!(value.get(), 255);
    host.press(10.0, 10.0, 1);
    host.move_to(10.0, 60.0);
    // 127.5 is as near to one as to the other.
    assert_eq!(value.get(), 128);
    host.release(10.0, 60.0);

    let value = state(i32::MAX - 1);
    let (control, _) = knob(&value, i32::MIN..=i32::MAX);
    let mut host = Host::new(control);
    host.key(KeyCode::Tab);
    host.key(KeyCode::PageUp);
    assert_eq!(value.get(), i32::MAX);
    host.key(KeyCode::Home);
    host.key(KeyCode::PageDown);
    assert_eq!(value.get(), i32::MIN);

    // The last step does not reach the end.
    let value = state(1.0_f64);
    let (control, _) = knob(&value, 1.0..=10.0);
    let mut host = Host::new(control.snap(4.0));
    host.key(KeyCode::Tab);
    let mut seen = Vec::new();
    for key in [
        KeyCode::Up,
        KeyCode::Up,
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::End,
    ] {
        host.key(key);
        seen.push(value.get());
    }
    assert_eq!(seen, [5.0, 9.0, 9.0, 5.0, 9.0]);
    host.press(10.0, 10.0, 1);
    host.move_to(10.0, 50.0);
    assert_eq!(value.get(), 5.0);
    host.release(10.0, 50.0);

    // One that does, but for rounding, reaches it exactly.
    let value = state(0.6_f64);
    let (control, _) = knob(&value, 0.0..=0.7);
    let mut host = Host::new(control.snap(0.1));
    host.key(KeyCode::Tab);
    host.key(KeyCode::Up);
    assert_eq!(value.get(), 0.7);
}

#[test]
fn a_scale_places_the_values() {
    let value = state(1.0_f64);
    let (control, _) = knob(&value, 1.0..=10_000.0);
    let mut host = Host::new(control.scale(
        |value| value.log10() / 4.0,
        |fraction| 10_f64.powf(fraction * 4.0),
    ));
    let near = |expected: f64| {
        let off = value.get() / expected;
        assert!((off - 1.0).abs() < 1e-4, "{}", value.get());
    };
    host.press(10.0, 30.0, 1);
    host.move_to(10.0, 5.0);
    near(10.0);
    host.move_to(10.0, -20.0);
    near(100.0);
    host.release(10.0, -20.0);
    // A hundredth of the way.
    host.key(KeyCode::Up);
    near(100.0 * 10_f64.powf(0.04));
    host.act(AccessibilityAction::SetValue(50.0));
    near(50.0);
}

#[test]
fn keys_do_not_get_stuck_between_steps_or_at_an_end_without_end() {
    let value = state(20.0_f64);
    let (control, _) = knob(&value, 20.0..=20_480.0);
    let mut host = Host::new(control.snap(10.0).scale(
        |value| (value / 20.0).log2() / 10.0,
        |fraction| 20.0 * (fraction * 10.0).exp2(),
    ));
    host.key(KeyCode::Tab);
    let mut seen = Vec::new();
    for key in [KeyCode::Up, KeyCode::Up, KeyCode::Down, KeyCode::PageUp] {
        host.key(key);
        seen.push(value.get());
    }
    assert_eq!(seen, [30.0, 40.0, 30.0, 60.0]);
    // From a value between two of them, more is not less.
    value.set(21.0);
    host.key(KeyCode::Up);
    assert_eq!(value.get(), 30.0);
    host.key(KeyCode::End);
    host.key(KeyCode::Up);
    assert_eq!(value.get(), 20_480.0);

    // Silence at the lower end.
    let value = state(f32::NEG_INFINITY);
    let (control, log) = knob(&value, f32::NEG_INFINITY..=6.0);
    let to_fraction = |level: f32| f64::from((level + 60.0) / 66.0).max(0.0);
    let to_level = |fraction: f64| match fraction as f32 {
        fraction if fraction <= 0.0 => f32::NEG_INFINITY,
        fraction => fraction * 66.0 - 60.0,
    };
    let mut host = Host::new(control.step(1.0).scale(to_fraction, to_level));
    assert_eq!(host.slider().properties.range.unwrap().step, 0.0);
    host.key(KeyCode::Tab);
    host.key(KeyCode::Up);
    assert!((value.get() + 59.34).abs() < 1e-3, "{}", value.get());
    host.key(KeyCode::Up);
    assert!((value.get() + 58.34).abs() < 1e-3, "{}", value.get());
    host.key(KeyCode::Home);
    assert_eq!(value.get(), f32::NEG_INFINITY);
    log.0.take();
    host.key(KeyCode::Down);
    log.expect(&[]);
}

#[test]
fn a_model_can_make_something_else_of_the_value() {
    let value = state(0.0_f64);
    let (control, log) = knob(&value, 0.0..=1.0);
    let model = value.clone();
    let mut host = Host::new(control.set_with(move |value| model.set((value * 4.0).round() / 4.0)));
    host.press(10.0, 30.0, 1);
    let mut seen = Vec::new();
    for y in [25.0, 20.0, 15.0, 10.0, 5.0] {
        host.move_to(10.0, y);
        seen.push(value.get());
    }
    // The drag goes on from what it asked for, so it does not get stuck.
    assert_eq!(seen, [0.0, 0.0, 0.25, 0.25, 0.25]);
    host.release(10.0, 5.0);
    assert_eq!(log.0.take().len(), 7);
}

#[test]
fn a_range_with_nothing_in_it_does_nothing() {
    for range in [
        1.0..=1.0,
        2.0..=1.0,
        f64::NAN..=1.0,
        0.0..=f64::NAN,
        0.0..=f64::INFINITY,
    ] {
        let value = state(0.5_f64);
        let (control, log) = knob(&value, range);
        let shown = Rc::new(Cell::new(1.0));
        let fraction = shown.clone();
        let mut host = Host::new(control.reset_to(0.7).content(move |state| {
            fraction.set(state.fraction);
            Rectangle::new().frame(40.0, 40.0)
        }));
        assert_eq!(shown.get(), 0.0);
        host.press(10.0, 30.0, 1);
        host.move_to(10.0, 10.0);
        host.release(10.0, 10.0);
        host.press(10.0, 10.0, 2);
        host.release(10.0, 10.0);
        host.tap(1000, 10.0, 10.0);
        host.tap(1100, 10.0, 10.0);
        assert!(!host.key(KeyCode::Up));
        host.act(AccessibilityAction::Increment);
        host.act(AccessibilityAction::SetValue(0.8));
        log.expect(&[]);
        assert_eq!(value.get(), 0.5);
    }
}

#[test]
fn numbers_that_are_none_are_shown_at_the_beginning_and_never_written() {
    let value = state(f64::NAN);
    let (control, log) = knob(&value, 1.0..=2.0);
    let strange = control.clone().scale(|_| f64::NAN, |_| f64::NAN);
    let mut host = Host::new(control);
    assert_eq!(host.slider().properties.range.unwrap().value, 1.0);
    host.click(10.0, 10.0);
    log.expect(&["Started", "Ended"]);
    host.act(AccessibilityAction::SetValue(f32::NAN));
    log.expect(&[]);
    host.key(KeyCode::Up);
    log.expect(&["Started", "1.01", "Ended"]);

    let mut host = Host::new(strange);
    host.press(10.0, 30.0, 1);
    host.move_to(10.0, 10.0);
    host.release(10.0, 10.0);
    host.key(KeyCode::Up);
    log.expect(&["Started", "Ended"]);
}

/// Shows a control that depends on a state of the test.
#[derive(Clone)]
struct Showing<T: Clone + 'static> {
    state: State<T>,
    build: Rc<dyn Fn(T) -> Box<dyn View>>,
}

impl<T: Clone + 'static> Showing<T> {
    fn new<V: View + 'static>(state: &State<T>, build: impl Fn(T) -> V + 'static) -> Self {
        Self {
            state: state.clone(),
            build: Rc::new(move |value| Box::new(build(value))),
        }
    }
}

impl<T: Clone + 'static> View for Showing<T> {
    fn create_element(&self) -> Box<dyn Element> {
        let build = |view: &Self| (view.build)(view.state.get());
        Box::new(scarlet_ui_core::ComponentElement::new_with_builder(
            self.clone(),
            build,
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.state]
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[test]
fn a_drag_goes_on_when_the_control_is_described_anew() {
    let (value, end) = (state(0.0_f64), state(1.0));
    let (control, log) = knob(&value, 0.0..=1.0);
    drop(control);
    let number = value.clone();
    let mut host = Host::new(Showing::new(&end, move |end| {
        ValueControl::new(number.clone(), 0.0..=end)
            .drag(DragMapping::vertical(100.0))
            .content(|_| Rectangle::new().frame(40.0, 40.0))
    }));
    host.press(10.0, 30.0, 1);
    host.move_to(10.0, 20.0);
    assert!((value.get() - 0.1).abs() < 1e-6);
    end.set(10.0);
    host.frame();
    assert!((value.get() - 0.1).abs() < 1e-6);
    host.move_to(10.0, 10.0);
    assert!((value.get() - 2.0).abs() < 1e-5, "{}", value.get());
    host.release(10.0, 10.0);
    log.expect(&[]);
}

#[test]
fn a_control_that_goes_during_a_drag_brings_the_old_value_back() {
    for disables in [false, true] {
        let (value, shown) = (state(0.4_f64), state(true));
        let (control, log) = knob(&value, 0.0..=1.0);
        let mut host = Host::new(Showing::new(&shown, move |shown| {
            let there = shown || disables;
            HStack::new((there.then(|| control.clone().enabled(shown)),))
        }));
        host.press(10.0, 30.0, 1);
        host.move_to(10.0, 20.0);
        log.expect(&["Started", "0.5"]);
        shown.set(false);
        host.frame();
        log.expect(&["0.4", "Cancelled"]);
        host.move_to(10.0, 10.0);
        host.release(10.0, 10.0);
        host.frame();
        log.expect(&[]);
        assert_eq!(value.get(), 0.4);
    }
}

#[test]
fn a_disabled_control_takes_nothing_and_tells_its_content() {
    let value = state(0.4_f64);
    let (control, log) = knob(&value, 0.0..=1.0);
    let enabled = Rc::new(Cell::new(true));
    let shown = enabled.clone();
    let control = control.reset_to(0.5).content(move |state| {
        shown.set(state.enabled);
        assert!(!state.focused && !state.hovered && !state.dragging);
        Rectangle::new().frame(40.0, 40.0)
    });
    for by_itself in [true, false] {
        enabled.set(true);
        let control = control.clone().enabled(!by_itself);
        let mut host = Host::new(HStack::new((control,)).disabled(!by_itself));
        assert!(!enabled.get());
        host.press(10.0, 30.0, 2);
        host.move_to(10.0, 10.0);
        host.release(10.0, 10.0);
        host.key(KeyCode::Tab);
        host.key(KeyCode::Up);
        host.tap(1000, 10.0, 10.0);
        host.tap(1100, 10.0, 10.0);
        assert!(!host.act(AccessibilityAction::Increment));
        assert!(host.slider().properties.disabled);
        log.expect(&[]);
    }
}

#[test]
fn assistive_technology_reads_and_changes_one_slider() {
    let value = state(-6.0_f32);
    let (control, log) = knob(&value, -60.0..=6.0);
    let control = control
        .snap(0.5)
        .value_text(|value| format!("{value} dB"))
        .accessibility_label("Level");
    let mut host = Host::new(control);
    let nodes = host.pipeline.accessibility_tree().nodes.len();
    // The window and the control, and nothing of its content.
    assert_eq!(nodes, 2);
    let slider = host.slider().properties;
    assert_eq!((&*slider.label, &*slider.value), ("Level", "-6 dB"));
    let range = slider.range.unwrap();
    assert_eq!((range.value, range.min, range.max), (-6.0, -60.0, 6.0));
    let actions = AccessibilityActions::ADJUST
        .union(AccessibilityActions::SET_VALUE)
        .union(AccessibilityActions::FOCUS);
    assert_eq!(slider.actions, actions);

    assert!(host.act(AccessibilityAction::SetValue(-3.3)));
    assert!(host.act(AccessibilityAction::SetValue(99.0)));
    log.expect(&["Started", "-3.5", "Ended", "Started", "6.0", "Ended"]);
    assert!(host.act(AccessibilityAction::Decrement));
    log.expect(&["Started", "5.5", "Ended"]);
    assert_eq!(host.slider().properties.value, "5.5 dB");

    let value = state(0.0_f64);
    let mut host = Host::new(knob(&value, 0.0..=1.0).0);
    assert!(host.act(AccessibilityAction::SetValue(0.3)));
    assert_eq!(value.get(), 0.3);
}

#[test]
fn the_pointer_reaches_what_is_behind_a_part_that_is_not_the_control() {
    let value = state(0.0_f64);
    let clicks = Rc::new(Cell::new(0));
    let count = clicks.clone();
    let (control, log) = knob(&value, 0.0..=1.0);
    let thumb = control
        .drag(DragMapping::vertical_track(0.0, 0.0))
        .hit_area(|at, size| at.x < size.width / 2.0);
    let behind = Rectangle::new()
        .frame(40.0, 40.0)
        .on_click(move || count.set(count.get() + 1));
    let mut host = Host::new(ZStack::new((behind, thumb)).frame(40.0, 40.0));
    host.click(30.0, 10.0);
    assert_eq!(clicks.get(), 1);
    log.expect(&[]);
    host.click(10.0, 10.0);
    assert_eq!(clicks.get(), 1);
    log.expect(&["Started", "0.75", "Ended"]);
}

#[test]
fn the_content_hears_of_the_pointer_and_the_focus() {
    let value = state(0.4_f64);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let states = seen.clone();
    let control = ValueControl::new(value.clone(), 0.0..=1.0).content(move |state| {
        let flags = [
            (state.hovered, 'h'),
            (state.dragging, 'd'),
            (state.focused, 'f'),
            (state.focus_ring, 'r'),
        ];
        let shown: String = (flags.iter())
            .filter(|(is, _)| *is)
            .map(|(_, name)| *name)
            .collect();
        states
            .borrow_mut()
            .push(format!("{:.2}{shown}", state.fraction));
        // More than one view below the pointer.
        HStack::new((
            Rectangle::new().frame(20.0, 40.0),
            Rectangle::new().frame(20.0, 40.0),
        ))
        .spacing(0.0)
    });
    let mut host = Host::new(control);
    let expect = |expected: &[&str]| {
        let mut states = seen.take();
        states.dedup();
        assert_eq!(states, expected);
    };
    expect(&["0.40"]);
    host.move_to(10.0, 10.0);
    host.move_to(30.0, 10.0);
    expect(&["0.40h"]);
    host.press(30.0, 10.0, 1);
    host.move_to(100.0, -2.0);
    host.release(100.0, -2.0);
    host.move_to(100.0, 100.0);
    expect(&["0.40hdf", "0.50hdf", "0.50f"]);
    host.click(100.0, 100.0);
    expect(&["0.50"]);
    host.key(KeyCode::Tab);
    host.key(KeyCode::Up);
    expect(&["0.50fr", "0.51fr"]);
}

#[test]
fn only_a_control_that_changes_is_described_and_drawn() {
    let value = state(0.4_f64);
    let counts: [Rc<Cell<usize>>; 3] = Default::default();
    let [described, drawn, around] = counts.clone();
    let control = ValueControl::new(value.clone(), 0.0..=1.0)
        .drag(DragMapping::vertical(100.0))
        .content(move |state| {
            described.set(described.get() + 1);
            let drawn = drawn.clone();
            Drawing::of(state.fraction as f32, move |ctx, size, fraction| {
                drawn.set(drawn.get() + 1);
                let filled = Size::new(size.width, size.height * fraction);
                ctx.fill_rect(Rect::new(Point::ZERO, filled), Color::RED);
            })
            .frame(40.0, 40.0)
        });
    let other = Showing::new(&state(()), move |()| {
        around.set(around.get() + 1);
        control.clone()
    });
    let mut host = Host::new(other);
    let took = || counts.each_ref().map(|count| count.replace(0));
    took();
    host.move_to(10.0, 30.0);
    host.press(10.0, 30.0, 1);
    took();
    for y in 1..=20 {
        host.move_to(10.0, 30.0 - y as f32);
        assert!(
            host.damaged > 0 && host.damaged <= 44 * 44,
            "{}",
            host.damaged
        );
    }
    assert_eq!(took(), [20, 20, 0]);
    // Neither to the side nor without a pointer that moves.
    for x in 11..30 {
        host.move_to(x as f32, 10.0);
        assert_eq!(host.damaged, 0);
    }
    for _ in 0..5 {
        host.frame();
        assert_eq!(host.damaged, 0);
    }
    assert_eq!(took(), [0, 0, 0]);
    host.release(29.0, 10.0);
    assert_eq!(took(), [1, 0, 0]);
    assert!(!host.pipeline.has_active_animation());
}
