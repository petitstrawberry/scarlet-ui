//! How the pill of a segmented picker is picked up and moved.

use super::super::tests::{Host, state};
use super::*;
use crate::accessibility::AccessibilityRole::RadioButton;
use crate::color::{ColorScheme, SystemColor};
use crate::event::{
    Event, MouseButton, MouseEvent, TouchChange, TouchFrame, TouchPhase, TouchPhase::*,
};
use crate::renderer::PaintCommand;
use crate::view::ViewExt;
use crate::views::{HStack, ScrollView, Spacer, VStack};
use core::cell::RefCell;

const NAMES: [(i32, &str); 4] = [(1, "One"), (2, "Two"), (3, "Three"), (4, "Four")];

fn picker(chosen: &State<i32>) -> Picker<i32> {
    (Picker::new(chosen.clone()).options(NAMES)).style(PickerStyle::Segmented)
}

fn segment(host: &Host, name: &str) -> Point {
    host.find(RadioButton, name).bounds.center()
}

fn finger(host: &mut Host, phase: TouchPhase, at: Point) {
    touch(host, 5, phase, at);
}

fn touch(host: &mut Host, id: u64, phase: TouchPhase, at: Point) {
    static SERIAL: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(1);
    let serial = SERIAL.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    let time_ns = serial * 16_000_000;
    host.pipeline.handle_event(&Event::TouchFrame(TouchFrame {
        seat_id: 1,
        serial: serial as _,
        time_ns,
        changes: alloc::vec![TouchChange {
            seat_id: 1,
            serial: serial as _,
            time_ns,
            id,
            phase,
            x: at.x,
            y: at.y,
            pressure: None,
            touch_major: None,
        }],
    }));
    host.frame();
}

fn move_to(host: &mut Host, at: Point) {
    host.mouse(MouseEvent::Moved { x: at.x, y: at.y });
}

fn settle(host: &mut Host) {
    for _ in 0..100 {
        if !host.pipeline.has_visual_animation() {
            return;
        }
        host.tick(16);
    }
    panic!("still moving");
}

/// The object of the picker, and what it draws now.
fn drawn(host: &Host) -> (bool, Vec<PaintCommand>) {
    fn find(element: &dyn Element) -> Option<&dyn Element> {
        let object = element.render_object();
        if object.is_some_and(|object| object.as_any().is::<super::super::ControlRenderObject>()) {
            return Some(element);
        }
        (element.children().iter()).find_map(|child| find(child.as_ref()))
    }
    let element = find(host.pipeline.element_tree().root().unwrap()).unwrap();
    let object = element.render_object().unwrap();
    let mut ctx = PaintContext::new();
    object.paint(&mut ctx, Point::ZERO);
    (object.reads_backdrop(), ctx.commands().to_vec())
}

fn is_lens(command: &PaintCommand) -> bool {
    matches!(command, PaintCommand::BackdropFilterRoundedRect { .. })
}

#[test]
fn a_press_lifts_the_pill_where_it_is_and_a_click_chooses_once() {
    let (chosen, calls) = (state(1), Rc::new(RefCell::new(Vec::new())));
    let log = calls.clone();
    let mut host = Host::new(picker(&chosen).on_change(move |value| log.borrow_mut().push(value)));
    let at = segment(&host, "Three");
    move_to(&mut host, at);
    let rest = host.screen.clone();
    host.press_at(at);
    assert!(host.screen != rest, "it is seen in the first frame");
    let (reads_backdrop, commands) = drawn(&host);
    assert_eq!(reads_backdrop, commands.iter().any(is_lens));
    settle(&mut host);
    assert_eq!(chosen.get(), 1, "nothing is chosen yet");
    let (reads_backdrop, commands) = drawn(&host);
    assert!(
        reads_backdrop && is_lens(commands.last().unwrap()),
        "on top"
    );
    let texts =
        (commands.iter()).filter(|command| matches!(command, PaintCommand::DrawText { .. }));
    assert_eq!(texts.count(), NAMES.len(), "each label is there once");
    host.release_at(at);
    assert_eq!((chosen.get(), &calls.borrow()[..]), (3, &[3][..]));
    settle(&mut host);
    host.click_at(at);
    assert_eq!(calls.borrow().len(), 1, "it is chosen already");
    assert!(!drawn(&host).0);

    // Nothing is left of all that.
    let mut fresh = Host::new(picker(&chosen));
    move_to(&mut fresh, at);
    assert!(host.screen == fresh.screen);
}

#[test]
fn the_pill_follows_beside_the_picker_and_is_chosen_where_it_is_let_go() {
    for by_touch in [false, true] {
        let chosen = state(1);
        let mut host = Host::new(picker(&chosen));
        let (one, three) = (segment(&host, "One"), segment(&host, "Three"));
        let go = |host: &mut Host, phase, at: Point| match (by_touch, phase) {
            (true, _) => finger(host, phase, at),
            (_, Down) => host.press_at(at),
            (_, Move) => move_to(host, at),
            _ => host.release_at(at),
        };
        go(&mut host, Down, one);
        for step in 1..=10 {
            let x = one.x + (three.x - one.x) * step as f32 / 10.0;
            go(&mut host, Move, Point::new(x, one.y));
            host.tick(16);
        }
        let below = Point::new(three.x, one.y + 90.0);
        go(&mut host, Move, below);
        settle(&mut host);
        assert!(drawn(&host).0, "touch: {by_touch}: it is still held");
        assert_eq!(chosen.get(), 1);
        go(&mut host, Up, below);
        assert_eq!(chosen.get(), 3, "touch: {by_touch}");
        settle(&mut host);
    }
}

#[test]
fn a_fast_pill_stays_on_the_track() {
    let chosen = state(1);
    let mut host = Host::new(picker(&chosen));
    let (one, four) = (segment(&host, "One"), segment(&host, "Four"));
    let width = (four.x - one.x) / 3.0 * 4.0;
    host.press_at(one);
    for at in [four, one, four, one] {
        move_to(&mut host, at);
        for _ in 0..8 {
            host.tick(16);
            for command in drawn(&host).1 {
                if let PaintCommand::FillRoundedRect { rect, .. } = command {
                    assert!(
                        rect.left() >= -1.01 && rect.right() <= width + 1.01,
                        "{rect:?}"
                    );
                }
            }
        }
    }
    host.release_at(one);
}

#[test]
fn a_finger_taps_or_rests_to_choose_and_sees_the_press() {
    for frames in [1, 80] {
        let chosen = state(1);
        let mut host = Host::new(picker(&chosen));
        let rest = host.screen.clone();
        let two = segment(&host, "Two");
        finger(&mut host, Down, two);
        assert!(host.screen != rest, "in the first frame");
        for _ in 0..frames {
            host.tick(16);
            // The clock of the finger goes on as well.
            finger(&mut host, Move, two);
        }
        assert_eq!(chosen.get(), 1);
        finger(&mut host, Up, two);
        assert_eq!(chosen.get(), 2, "after {frames} frames");
        settle(&mut host);
        assert!(host.screen == Host::new(picker(&chosen)).screen);
    }
}

#[test]
fn what_cancels_a_press_puts_the_pill_back() {
    let chosen = state(2);
    let mut host = Host::new(picker(&chosen));
    let (two, four) = (segment(&host, "Two"), segment(&host, "Four"));
    let rest = host.screen.clone();
    finger(&mut host, Down, four);
    host.tick(48);
    finger(&mut host, Cancel, four);
    settle(&mut host);
    assert!(host.screen == rest);

    // A second finger on the same picker.
    finger(&mut host, Down, two);
    finger(&mut host, Move, Point::new(two.x + 20.0, two.y));
    touch(&mut host, 6, Down, four);
    settle(&mut host);
    assert!(host.screen == rest);
    touch(&mut host, 6, Up, four);
    finger(&mut host, Up, four);
    assert_eq!(chosen.get(), 2);

    move_to(&mut host, two);
    let rest = host.screen.clone();
    host.press_at(four);
    host.tick(48);
    host.mouse(MouseEvent::ButtonCancelled {
        button: MouseButton::Left,
        x: four.x,
        y: four.y,
    });
    move_to(&mut host, two);
    settle(&mut host);
    assert!(host.screen == rest);
    host.release_at(two);
    assert_eq!(chosen.get(), 2);
}

#[test]
fn disabling_a_held_picker_drops_the_pill() {
    let (chosen, enabled) = (state(1), state(true));
    let (shown, value) = (enabled.clone(), chosen.clone());
    let view = crate::views::rebuilt::Rebuilt::new(enabled.clone(), move |_| {
        picker(&value).enabled(shown.get())
    });
    let mut host = Host::new(view);
    let three = segment(&host, "Three");
    host.press_at(three);
    host.tick(100);
    enabled.set(false);
    host.frame();
    settle(&mut host);
    host.release_at(three);
    assert_eq!(chosen.get(), 1);
    assert!(!drawn(&host).0);
    host.press_at(three);
    assert!(!host.pipeline.has_visual_animation());
}

#[test]
fn a_picker_at_rest_asks_for_no_frames_and_nor_does_a_held_one() {
    let chosen = state(1);
    let mut host = Host::new(picker(&chosen));
    assert!(!host.pipeline.has_visual_animation());
    let two = segment(&host, "Two");
    host.press_at(two);
    settle(&mut host);
    assert!(drawn(&host).0);
    // Each frame of the way back is drawn with and without the lens as told.
    host.mouse(MouseEvent::ButtonReleased {
        button: MouseButton::Left,
        x: two.x,
        y: two.y,
        click_count: 1,
    });
    while host.pipeline.has_visual_animation() {
        let (reads_backdrop, commands) = drawn(&host);
        assert_eq!(reads_backdrop, commands.iter().any(is_lens));
        host.tick(16);
    }
    assert!(!drawn(&host).0);
}

#[test]
fn a_scroll_view_goes_before_the_picker_in_it() {
    let chosen = state(1);
    let near = |at: Point, x: f32, y: f32| Point::new(at.x + x, at.y + y);

    // Along the picker: a finger scrolls, a tap chooses, the mouse drags.
    let row = HStack::new((
        picker(&chosen).frame_width(320.0),
        Spacer::new().frame(600.0, 30.0),
    ));
    let mut host = Host::new(ScrollView::new(row).horizontal().frame_height(60.0));
    let two = segment(&host, "Two");
    finger(&mut host, Down, two);
    for x in [6.0, 14.0, 40.0] {
        finger(&mut host, Move, near(two, -x, 0.0));
    }
    assert!(segment(&host, "Two").x < two.x - 20.0, "it scrolls");
    finger(&mut host, Up, near(two, -40.0, 0.0));
    host.tick(3000);
    assert_eq!(chosen.get(), 1);
    let two = segment(&host, "Two");
    finger(&mut host, Down, two);
    finger(&mut host, Up, two);
    assert_eq!(chosen.get(), 2);
    host.tick(2000);
    let two = segment(&host, "Two");
    host.press_at(two);
    let three = segment(&host, "Three");
    move_to(&mut host, three);
    host.release_at(three);
    assert_eq!(chosen.get(), 3);

    // Across it: a finger scrolls up and down, and moves the pill sideways.
    let column = VStack::new((picker(&chosen), Spacer::new().frame(100.0, 900.0)));
    let mut host = Host::new(ScrollView::new(column));
    let (one, two) = (segment(&host, "One"), segment(&host, "Two"));
    finger(&mut host, Down, one);
    for x in [6.0, 14.0, two.x - one.x] {
        finger(&mut host, Move, near(one, x, 0.0));
    }
    finger(&mut host, Up, two);
    assert_eq!(chosen.get(), 2);
    finger(&mut host, Down, one);
    for y in [6.0, 14.0, 60.0] {
        finger(&mut host, Move, near(one, 0.0, -y));
    }
    finger(&mut host, Up, near(one, 0.0, -60.0));
    host.tick(2000);
    assert_eq!(chosen.get(), 2);
}

#[test]
fn where_motion_is_reduced_a_press_is_lit_and_nothing_moves() {
    crate::update_system_preferences(|preferences| preferences.reduces_motion = Some(true));
    let chosen = state(1);
    let mut host = Host::new(picker(&chosen));
    let (two, four) = (segment(&host, "Two"), segment(&host, "Four"));
    let rest = host.screen.clone();
    host.press_at(two);
    let on_two = host.screen.clone();
    assert!(on_two != rest);
    move_to(&mut host, four);
    assert!(host.screen != on_two, "the light follows");
    assert!(!drawn(&host).0);
    host.release_at(four);
    assert_eq!(chosen.get(), 4);
    settle(&mut host);
}

#[test]
fn a_held_label_stands_out_from_the_lens() {
    let luminance = |color: Color| {
        let linear = |part: f32| match part {
            part if part <= 0.04045 => part / 12.92,
            part => libm::powf((part + 0.055) / 1.055, 2.4),
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    };
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let page = picker(&state(1)).padding(20.0);
        let page = page.background(SystemColor::Background);
        let mut host = Host::new(page.color_scheme(scheme));
        let two = host.find(RadioButton, "Two").bounds;
        host.press_at(two.center());
        settle(&mut host);
        let ink = luminance(ColorPalette::of(scheme).text_primary());
        // At both ends of a long label, where its letters are. The glint above
        // and the light along the lower edge are brighter: in dark there is a
        // contrast of about 4 there.
        let row = |down: i32| (two.center().y as i32 + down) as usize;
        let ends = [two.left() + 9.0, two.right() - 9.0].map(|x| x as usize);
        for (x, y) in (-6..=6).flat_map(|down| ends.map(|x| (x, row(down)))) {
            let pixel = host.screen[y * 360 + x];
            let part = |shift: u32| ((pixel >> shift) & 0xff) as f32 / 255.0;
            let ground = luminance(Color::rgb_f32(part(16), part(8), part(0)));
            let contrast = (ink.max(ground) + 0.05) / (ink.min(ground) + 0.05);
            assert!(contrast >= 4.0, "{scheme:?}: {contrast} at {x}, {y}");
        }
    }
}

#[test]
fn a_held_picker_with_other_options_or_another_style_leaves_nothing() {
    for by_style in [false, true] {
        let (chosen, turn) = (state(1), state(0));
        let (value, turns) = (chosen.clone(), turn.clone());
        let mut host = Host::new(crate::views::rebuilt::Rebuilt::new(
            turn.clone(),
            move |_| match (turns.get(), by_style) {
                (0, _) => picker(&value),
                (_, true) => picker(&value).style(PickerStyle::Radio),
                (_, false) => Picker::new(value.clone())
                    .options([(1, "One"), (7, "Seven")])
                    .style(PickerStyle::Segmented),
            },
        ));
        let (three, four) = (segment(&host, "Three"), segment(&host, "Four"));
        host.press_at(three);
        host.tick(60);
        move_to(&mut host, four);
        host.tick(60);
        turn.set(1);
        host.frame();
        for _ in 0..4 {
            host.tick(16);
        }
        move_to(&mut host, three);
        host.release_at(three);
        settle(&mut host);
        assert_eq!(chosen.get(), 1, "by style: {by_style}");
        turn.set(0);
        host.frame();
        settle(&mut host);
        assert!(!drawn(&host).0);
        let mut fresh = Host::new(picker(&chosen));
        move_to(&mut fresh, three);
        move_to(&mut host, three);
        assert!(host.screen == fresh.screen, "by style: {by_style}");
    }
}
