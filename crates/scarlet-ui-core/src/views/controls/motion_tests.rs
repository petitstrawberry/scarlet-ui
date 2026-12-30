//! How controls look between two states.

use super::tests::{Host, state};
use super::*;
use crate::accessibility::AccessibilityRole;
use crate::animation::without_animation;
use crate::state::State;
use crate::view::ViewExt;
use crate::views::{ProgressView, Select, SelectStyle, Slider, SliderRenderObject, Toggle};
use alloc::string::String;

/// The pixels once nothing moves any more.
fn rest(host: &mut Host) -> Vec<u32> {
    host.tick(2000);
    assert!(!host.pipeline.has_visual_animation());
    host.screen.clone()
}

/// Check a change that comes from outside: the first frame shows some of it,
/// every frame leaves nothing old, it ends as if it had always been so, and
/// without animation it is there at once.
fn check_change<V: View + Clone>(view: impl Fn() -> V, change: impl Fn(), back: impl Fn()) {
    let mut host = Host::new(view());
    assert!(!host.pipeline.has_visual_animation(), "still at first");
    let before = host.screen.clone();
    change();
    assert!(host.frame(), "the first frame shows some of it");
    assert!(host.pipeline.has_visual_animation());
    let first = host.screen.clone();
    let mut steps = 0;
    while host.pipeline.has_visual_animation() {
        host.tick(16);
        steps += 1;
        assert!(steps < 40, "it takes too long");
    }
    let after = host.screen.clone();
    assert!(first != before && first != after);
    assert!(Host::new(view()).screen == after, "the same as a new one");
    assert!(!host.pipeline.has_dirty());

    without_animation(&back);
    host.frame();
    assert!(!host.pipeline.has_visual_animation());
    assert!(host.screen == before);
    // Also in the middle of a change.
    change();
    host.frame();
    without_animation(&back);
    host.frame();
    assert!(!host.pipeline.has_visual_animation());
    assert!(host.screen == before);
}

#[test]
fn state_from_outside_moves_every_control() {
    let on = state(false);
    let set = |value| {
        let on = on.clone();
        move || on.set(value)
    };
    check_change(|| Toggle::new(on.clone()), set(true), set(false));
    check_change(|| Checkbox::new("Box", on.clone()), set(true), set(false));

    let value = state(0.2_f32);
    let set = |new| {
        let value = value.clone();
        move || value.set(new)
    };
    check_change(|| Slider::new(value.clone()), set(0.8), set(0.2));
    let progress = || {
        let shown = value.clone();
        crate::views::rebuilt::Rebuilt::new(value.clone(), move |_| ProgressView::new(shown.get()))
    };
    check_change(progress, set(0.9), set(0.2));

    let number = state(1);
    for style in [PickerStyle::Segmented, PickerStyle::Radio] {
        let picker = || {
            let options = [(1, "One"), (2, "Two"), (3, "Three")];
            Picker::new(number.clone()).options(options).style(style)
        };
        let (change, back) = (number.clone(), number.clone());
        check_change(picker, move || change.set(3), move || back.set(1));
    }
}

#[test]
fn a_change_too_small_to_see_takes_no_frames() {
    let value = state(0.5_f32);
    let mut host = Host::new(Slider::new(value.clone()));
    value.set(0.502);
    host.frame();
    assert!(!host.pipeline.has_visual_animation());
}

fn press_and_release(view: impl View + Clone, role: AccessibilityRole, label: &str) {
    let mut host = Host::new(view);
    let node = host.find(role, label);
    // The buttons of a stepper are at its end.
    let at = Point::new(node.bounds.right() - 5.0, node.bounds.center().y);
    let (x, y) = (at.x as i32, at.y as i32);
    host.mouse(MouseEvent::Moved { x, y });
    let still = rest(&mut host);
    host.press_at(at);
    assert!(host.screen != still, "at once");
    assert!(host.pipeline.has_visual_animation());
    let held = rest(&mut host);
    assert!(held != still);
    host.mouse(MouseEvent::ButtonCancelled {
        button: MouseButton::Left,
        x,
        y,
    });
    assert!(host.screen != held && host.screen != still);
    while host.pipeline.has_visual_animation() {
        host.tick(16);
    }
    assert!(host.screen == still);
}

#[test]
fn controls_give_way_under_a_press_and_spring_back() {
    let on = state(true);
    let mixed = Checkbox::new("Box", on.clone()).mixed(true);
    press_and_release(mixed, AccessibilityRole::CheckBox, "Box");
    let toggle = Toggle::new(on).accessibility_label("Switch");
    press_and_release(toggle, AccessibilityRole::Switch, "Switch");
    let segments = Picker::new(state(2)).options([(1, "One"), (2, "Two")]);
    let segments = segments.style(PickerStyle::Segmented);
    press_and_release(segments, AccessibilityRole::RadioButton, "Two");
}

#[test]
fn a_pressed_stepper_moves_its_sign() {
    let count = state(1);
    let mut host = Host::new(Stepper::new(count.clone()));
    let bounds = host.find(AccessibilityRole::Stepper, "").bounds;
    let at = Point::new(bounds.right() - 6.0, bounds.center().y);
    host.press_at(at);
    assert_eq!(count.get(), 2);
    assert!(host.pipeline.has_visual_animation());
    host.release_at(at);
    rest(&mut host);
}

#[test]
fn accessibility_tells_the_new_state_at_once() {
    let on = state(false);
    let mut host = Host::new(Toggle::new(on.clone()).accessibility_label("Switch"));
    on.set(true);
    host.frame();
    assert!(host.pipeline.has_visual_animation());
    let node = host.find(AccessibilityRole::Switch, "Switch");
    assert_eq!(node.properties.toggled, Some(true));
}

fn thumb(host: &Host) -> f32 {
    fn find(element: &dyn Element) -> Option<f32> {
        let slider = element
            .render_object()
            .and_then(|object| object.as_any().downcast_ref::<SliderRenderObject>());
        if let Some(slider) = slider {
            return Some(slider.thumb_x());
        }
        let mut children = element.children().iter();
        children.find_map(|child| find(child.as_ref()))
    }
    find(host.pipeline.element_tree().root().unwrap()).unwrap()
}

#[test]
fn a_dragged_thumb_is_exactly_under_the_pointer() {
    let value = state(0.0_f32);
    let mut host = Host::new(Slider::new(value.clone()).accessibility_label("Size"));
    let bounds = host.find(AccessibilityRole::Slider, "Size").bounds;
    let at = |x: f32| Point::new(bounds.left() + x, bounds.center().y);
    let drag = |host: &mut Host, x: f32| {
        let at = at(x);
        let (x, y) = (at.x as i32, at.y as i32);
        host.mouse(MouseEvent::Moved { x, y });
    };
    // On the thumb.
    host.press_at(at(14.0));
    assert!((thumb(&host) - 14.0).abs() < 0.01);
    for x in [40.0, 180.0, 90.0] {
        drag(&mut host, x);
        assert!((thumb(&host) - x).abs() < 0.01);
    }
    host.release_at(at(90.0));

    // On the track, the value is there first. The thumb comes and then stays.
    let before = value.get();
    host.press_at(at(200.0));
    assert!(value.get() > before + 0.3);
    let start = thumb(&host);
    assert!(start > 90.0 && start < 199.0, "{start} is on the way");
    host.tick(60);
    assert!(thumb(&host) > start);
    host.tick(200);
    assert!((thumb(&host) - 200.0).abs() < 0.01);
    drag(&mut host, 150.0);
    assert!((thumb(&host) - 150.0).abs() < 0.01);
}

fn choices(style: SelectStyle, chosen: &State<usize>) -> impl View + Clone {
    let labels = ["Small", "Medium", "Large"].map(String::from).to_vec();
    let select = Select::new(labels, chosen.clone()).style(style);
    select.width(160.0).accessibility_label("Size")
}

#[test]
fn a_list_of_options_opens_and_closes_without_getting_in_the_way() {
    for style in [SelectStyle::Form, SelectStyle::Menu] {
        let chosen = state(0_usize);
        let mut host = Host::new(choices(style, &chosen));
        let node = host.find(AccessibilityRole::ComboBox, "Size");
        let at = node.bounds.center();
        host.press_at(at);
        let closed = host.screen.clone();
        let release = |at: Point| MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            x: at.x as i32,
            y: at.y as i32,
            click_count: 1,
        };
        host.mouse(release(at));
        assert!(host.screen != closed, "there is something to see at once");
        assert!(host.pipeline.has_visual_animation());
        let node = host.find(AccessibilityRole::ComboBox, "Size");
        assert_eq!(node.properties.expanded, Some(true));
        // An option can be chosen while the popup still appears.
        let large = host.find(AccessibilityRole::ListBoxOption, "Large");
        host.press_at(large.bounds.center());
        host.mouse(release(large.bounds.center()));
        assert_eq!(chosen.get(), 2);
        let node = host.find(AccessibilityRole::ComboBox, "Size");
        assert_eq!(node.properties.expanded, Some(false));
        assert!(host.pipeline.has_visual_animation());
        while host.pipeline.has_visual_animation() {
            host.tick(16);
        }
        host.mouse(MouseEvent::Moved { x: 0, y: 0 });
        let same = Host::new(choices(style, &chosen));
        assert!(host.screen == same.screen, "nothing of it is left");
    }
}

#[test]
fn a_fading_list_of_options_lets_clicks_through() {
    let (chosen, on) = (state(0_usize), state(false));
    let below = Checkbox::new("Below", on.clone());
    let view = crate::views::VStack::new((choices(SelectStyle::Form, &chosen), below));
    let mut host = Host::new(view.spacing(30.0));
    let select = host.find(AccessibilityRole::ComboBox, "Size").bounds;
    host.press_at(select.center());
    host.release_at(select.center());
    let covered = host.find(AccessibilityRole::CheckBox, "Below").bounds;
    let large = host.find(AccessibilityRole::ListBoxOption, "Large").bounds;
    assert!(large.bottom() > covered.top(), "the list covers it");
    host.key(KeyCode::Escape);
    // Again, but without waiting.
    host.press_at(select.center());
    host.release_at(select.center());
    let modifiers = KeyModifiers::empty();
    let keycode = KeyCode::Escape;
    let escape = Event::Keyboard(KeyEvent::Pressed { keycode, modifiers });
    host.pipeline.handle_event(&escape);
    host.frame();
    assert!(host.pipeline.has_visual_animation());
    host.press_at(covered.center());
    host.release_at(covered.center());
    assert!(on.get());
}

/// The largest part of the window that a frame of the motion draws again.
fn drawn_share(host: &mut Host) -> f32 {
    let mut largest = 0.0_f32;
    let mut frames = 0;
    while host.pipeline.has_visual_animation() {
        host.pipeline
            .advance_visual_animations(core::time::Duration::from_millis(16));
        let size = host.pipeline.window_size();
        let whole = size.width * size.height;
        if let Some((_, damage)) = host.pipeline.render_with_damage() {
            let areas = damage.map(|damage| damage.iter().map(|rect| rect.2 * rect.3).sum::<u32>());
            largest = largest.max(areas.map_or(1.0, |area| area as f32 / whole));
        }
        frames += 1;
    }
    assert!(frames > 2);
    largest
}

#[test]
fn motion_draws_only_the_place_of_the_control() {
    let on = state(false);
    let mut host = Host::new(Toggle::new(on.clone()));
    on.set(true);
    host.frame();
    let share = drawn_share(&mut host);
    assert!(share < 0.1, "{share}");

    let mut host = Host::new(choices(SelectStyle::Form, &state(0_usize)));
    let at = host
        .find(AccessibilityRole::ComboBox, "Size")
        .bounds
        .center();
    host.press_at(at);
    let (x, y) = (at.x as i32, at.y as i32);
    host.mouse(MouseEvent::ButtonReleased {
        button: MouseButton::Left,
        x,
        y,
        click_count: 1,
    });
    let share = drawn_share(&mut host);
    assert!(share < 0.6, "{share}");
}

#[test]
fn controls_change_at_once_where_motion_is_reduced() {
    /// The change is there in one frame, and is the same as with motion.
    fn check<V: View + Clone>(name: &str, view: impl Fn() -> V, change: impl Fn()) {
        let mut host = Host::new(view());
        change();
        assert!(host.frame(), "{name}: it changes");
        assert!(!host.pipeline.has_visual_animation(), "{name}: it moves");
        assert!(Host::new(view()).screen == host.screen, "{name}");
    }

    crate::update_system_preferences(|preferences| preferences.reduces_motion = Some(true));
    let on = state(false);
    let turn_on = || on.set(!on.get());
    check("toggle", || Toggle::new(on.clone()), turn_on);
    check("checkbox", || Checkbox::new("Box", on.clone()), turn_on);
    let value = state(0.2_f32);
    check("slider", || Slider::new(value.clone()), || value.set(0.8));
    let number = state(1);
    for style in [PickerStyle::Segmented, PickerStyle::Radio] {
        let picker = || {
            let options = [(1, "One"), (2, "Two"), (3, "Three")];
            Picker::new(number.clone()).options(options).style(style)
        };
        check("picker", picker, || number.set(number.get() % 3 + 1));
    }

    // The bar of a progress view tells something with its movement.
    let shown = value.clone();
    let mut host = Host::new(crate::views::rebuilt::Rebuilt::new(
        value.clone(),
        move |_| ProgressView::new(shown.get()),
    ));
    value.set(0.1);
    host.frame();
    assert!(host.pipeline.has_visual_animation());

    // A part of the window can decide for itself, also when it gets an event
    // and whatever changes the value.
    for system in [false, true] {
        crate::update_system_preferences(|preferences| preferences.reduces_motion = Some(system));
        for reduces in [true, false] {
            let on = state(false);
            let mut host = Host::new(Toggle::new(on.clone()).reduce_motion(reduces));
            host.press_at(Point::new(30.0, 30.0));
            assert_eq!(host.pipeline.has_visual_animation(), !reduces);
            host.release_at(Point::new(30.0, 30.0));
            host.tick(2000);
            on.set(!on.get());
            host.frame();
            assert_eq!(host.pipeline.has_visual_animation(), !reduces);
            host.tick(2000);

            let number = state(1);
            let options = [(1, "One"), (2, "Two"), (3, "Three")];
            let picker = Picker::new(number.clone()).options(options);
            let mut host = Host::new(picker.style(PickerStyle::Segmented).reduce_motion(reduces));
            number.set(3);
            host.frame();
            assert_eq!(host.pipeline.has_visual_animation(), !reduces);
            host.tick(2000);
            let one = host
                .find(AccessibilityRole::RadioButton, "One")
                .bounds
                .center();
            host.press_at(one);
            host.release_at(one);
            assert_eq!(number.get(), 1);
        }
    }
}
