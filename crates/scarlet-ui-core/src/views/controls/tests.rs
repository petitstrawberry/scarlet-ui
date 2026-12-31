use super::picker::Choices;
use super::*;
use crate::accessibility::{AccessibilityActionRequest, AccessibilityNode, AccessibilityRole};
use crate::environment::EnvironmentView;
use crate::event::TouchGesture;
use crate::pipeline::RenderingPipeline;
use crate::renderer::PresentedFrame;
use crate::state::{State, generate_state_id};
use crate::view::ViewExt;
use crate::views::rebuilt::Rebuilt;
use crate::views::{HStack, Text, VStack, Window};
use alloc::rc::Rc;
use core::cell::RefCell;

const WIDTH: usize = 360;
const HEIGHT: usize = 260;

pub(in crate::views) fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

pub(in crate::views) struct Host {
    pub(in crate::views) pipeline: RenderingPipeline,
    pub(in crate::views) screen: Vec<u32>,
}

impl Host {
    pub(in crate::views) fn new(content: impl View + Clone) -> Self {
        let mut pipeline = RenderingPipeline::new();
        let window = Window::new("Test", content.padding(20.0)).decorated(false);
        pipeline.set_root(
            window
                .size(Size::new(WIDTH as f32, HEIGHT as f32))
                .create_element(),
        );
        pipeline.layout_initial();
        let mut host = Self {
            pipeline,
            screen: Vec::new(),
        };
        host.frame();
        host
    }

    fn snapshot(&mut self) -> Option<Vec<u32>> {
        let PresentedFrame::Cpu { buffer, .. } = self.pipeline.render_for_present().unwrap() else {
            return None;
        };
        let pixels = (0..HEIGHT as u32).flat_map(|y| (0..WIDTH as u32).map(move |x| (x, y)));
        Some(
            pixels
                .map(|(x, y)| buffer.get_pixel(x, y).unwrap())
                .collect(),
        )
    }

    /// Present, and check that nothing old is left where only a part was drawn.
    /// Return whether anything changed.
    pub(in crate::views) fn frame(&mut self) -> bool {
        let before = self.screen.clone();
        if let Some(screen) = self.snapshot() {
            self.screen = screen;
        }
        self.pipeline.request_redraw();
        let full = self.snapshot().expect("a requested redraw presents");
        assert!(full == self.screen, "something old is left");
        before != self.screen
    }

    pub(in crate::views) fn tick(&mut self, ms: u64) -> bool {
        self.pipeline
            .advance_visual_animations(Duration::from_millis(ms));
        self.frame()
    }

    pub(in crate::views) fn key(&mut self, keycode: KeyCode) -> bool {
        let modifiers = KeyModifiers::empty();
        let pressed = Event::Keyboard(KeyEvent::Pressed { keycode, modifiers });
        let handled = self.pipeline.handle_event(&pressed);
        let released = Event::Keyboard(KeyEvent::Released { keycode, modifiers });
        self.pipeline.handle_event(&released);
        self.frame();
        self.tick(1000);
        handled
    }

    pub(in crate::views) fn mouse(&mut self, event: MouseEvent) {
        self.pipeline.handle_event(&Event::Mouse(event));
        self.frame();
    }

    pub(in crate::views) fn press_at(&mut self, at: Point) {
        let (x, y) = (at.x, at.y);
        self.mouse(MouseEvent::Moved { x, y });
        self.mouse(MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x,
            y,
            click_count: 1,
        });
    }

    pub(in crate::views) fn release_at(&mut self, at: Point) {
        self.mouse(MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            x: at.x,
            y: at.y,
            click_count: 1,
        });
        self.tick(1000);
    }

    pub(in crate::views) fn click_at(&mut self, at: Point) {
        self.press_at(at);
        self.release_at(at);
    }

    pub(in crate::views) fn find(&self, role: AccessibilityRole, label: &str) -> AccessibilityNode {
        let tree = self.pipeline.accessibility_tree();
        let found = (tree.nodes.iter())
            .find(|node| node.properties.role == role && node.properties.label == label);
        found
            .unwrap_or_else(|| panic!("no {role:?} {label:?} in {tree:#?}"))
            .clone()
    }

    pub(in crate::views) fn click(&mut self, role: AccessibilityRole, label: &str) {
        self.click_at(self.find(role, label).bounds.center());
    }

    pub(in crate::views) fn act(
        &mut self,
        node: &AccessibilityNode,
        action: AccessibilityAction,
    ) -> bool {
        let request = AccessibilityActionRequest {
            target: node.id,
            action,
        };
        let done = self.pipeline.perform_accessibility_action(&request);
        self.frame();
        self.tick(1000);
        done
    }
}

use AccessibilityRole::{CheckBox, RadioButton, RadioGroup};

#[test]
fn a_check_box_is_checked_by_pointer_keys_and_assistive_technology() {
    let is_on = state(false);
    let calls = Rc::new(RefCell::new(Vec::new()));
    let log = calls.clone();
    let mut host = Host::new(
        Checkbox::new("I agree", is_on.clone()).on_change(move |on| log.borrow_mut().push(on)),
    );
    let blank = host.screen.clone();
    assert_eq!(
        host.find(CheckBox, "I agree").properties.toggled,
        Some(false)
    );
    // The label is a part of it.
    let bounds = host.find(CheckBox, "I agree").bounds;
    assert!(bounds.size.width > 50.0);
    host.click_at(Point::new(bounds.right() - 3.0, bounds.center().y));
    assert!(is_on.get());
    assert!(host.screen != blank);
    assert_eq!(
        host.find(CheckBox, "I agree").properties.toggled,
        Some(true)
    );
    host.key(KeyCode::Tab);
    assert!(host.key(KeyCode::Space));
    assert!(!is_on.get());
    let node = host.find(CheckBox, "I agree");
    assert!(host.act(&node, AccessibilityAction::Activate));
    assert_eq!(*calls.borrow(), [true, false, true]);
    // Changes from elsewhere show, and are not reported as the user's.
    is_on.set(false);
    host.frame();
    assert_eq!(
        host.find(CheckBox, "I agree").properties.toggled,
        Some(false)
    );
    assert_eq!(calls.borrow().len(), 3);
}

#[test]
fn a_press_that_ends_elsewhere_does_nothing() {
    let is_on = state(false);
    let mut host = Host::new(Checkbox::new("Box", is_on.clone()));
    let at = host.find(CheckBox, "Box").bounds.center();
    host.press_at(at);
    let away = Point::new(at.x, at.y + 100.0);
    host.mouse(MouseEvent::Moved {
        x: away.x,
        y: away.y,
    });
    host.release_at(away);
    assert!(!is_on.get());
}

#[test]
fn a_mixed_check_box_turns_everything_on() {
    let is_on = state(true);
    let mut host = Host::new(Checkbox::new("All", is_on.clone()).mixed(true));
    assert_eq!(host.find(CheckBox, "All").properties.toggled, None);
    host.click(CheckBox, "All");
    assert!(is_on.get());
}

#[test]
fn disabled_controls_look_and_act_like_it() {
    let (is_on, count, choice) = (state(false), state(1), state(0));
    let view = |enabled: bool| -> EnvironmentView<_> {
        VStack::new((
            Checkbox::new("Box", is_on.clone()),
            Stepper::new(count.clone()).label(|n| alloc::format!("{n}")),
            Picker::new(choice.clone())
                .options([(0, "Zero"), (1, "One")])
                .style(PickerStyle::Radio),
        ))
        .disabled(!enabled)
    };
    let enabled = Host::new(view(true));
    let mut host = Host::new(view(false));
    assert!(host.screen != enabled.screen);
    for (role, label) in [
        (CheckBox, "Box"),
        (AccessibilityRole::Stepper, "1"),
        (RadioButton, "One"),
    ] {
        let node = host.find(role, label);
        assert!(node.properties.disabled, "{label}");
        let bounds = node.bounds;
        host.click_at(Point::new(bounds.right() - 5.0, bounds.center().y));
        assert!(!host.act(&node, AccessibilityAction::Activate));
        assert!(!host.act(&node, AccessibilityAction::Increment));
    }
    host.key(KeyCode::Tab);
    host.key(KeyCode::Space);
    assert_eq!((is_on.get(), count.get(), choice.get()), (false, 1, 0));
}

#[test]
fn a_tap_acts_where_it_was() {
    let count = state(5);
    let mut element = Stepper::new(count.clone()).create_element();
    element.layout(LayoutConstraints::loose(300.0, 100.0));
    for (x, expected) in [(10.0, 4), (40.0, 5), (45.0, 6)] {
        let tap = TouchGesture::Tap { id: 1, x, y: 10.0 };
        assert!(element.handle_event(&Event::TouchGesture(tap), Phase::Target));
        assert_eq!(count.get(), expected);
    }
}

#[test]
fn a_stepper_keeps_to_its_range_and_steps_while_held() {
    let count = state(3);
    let view = Stepper::new(count.clone())
        .range(0..=20)
        .label(|count| alloc::format!("Copies: {count}"));
    let mut host = Host::new(view);
    let bounds = host.find(AccessibilityRole::Stepper, "Copies: 3").bounds;
    let up = Point::new(bounds.right() - 6.0, bounds.center().y);
    let down = Point::new(bounds.right() - 40.0, bounds.center().y);
    host.press_at(up);
    assert_eq!(count.get(), 4, "at once");
    let mut hold = |host: &mut Host, ms: u64| {
        for _ in 0..ms / 10 {
            host.pipeline
                .advance_interaction_animations(Duration::from_millis(10));
        }
        host.frame();
    };
    hold(&mut host, 400);
    assert_eq!(count.get(), 4);
    hold(&mut host, 170);
    assert_eq!(count.get(), 7);
    host.release_at(up);
    hold(&mut host, 1000);
    assert_eq!(count.get(), 7);
    host.press_at(down);
    hold(&mut host, 3000);
    assert_eq!(count.get(), 0, "not less");
    host.release_at(down);
    host.key(KeyCode::Tab);
    assert!(host.key(KeyCode::Down));
    assert_eq!(count.get(), 0);
    assert!(host.key(KeyCode::Up));
    assert_eq!(count.get(), 1);
    let node = host.find(AccessibilityRole::Stepper, "Copies: 1");
    let range = node.properties.range.unwrap();
    assert_eq!((range.value, range.min, range.max), (1.0, 0.0, 20.0));
    assert!(host.act(&node, AccessibilityAction::Increment));
    assert_eq!(count.get(), 2);
}

#[test]
fn steps_of_fractions_do_not_drift() {
    let value = state(0.0_f64);
    let stepper = Stepper::new(value.clone()).step(0.1).range(0.0..=1000.0);
    for _ in 0..1000 {
        stepper.step_to(true);
    }
    assert!((value.get() - 100.0).abs() < 1e-9, "{}", value.get());
    // From between two steps to the next one.
    value.set(0.25);
    stepper.step_to(true);
    assert!((value.get() - 0.3).abs() < 1e-9);
    value.set(0.25);
    stepper.step_to(false);
    assert!((value.get() - 0.2).abs() < 1e-9);
    assert_eq!(250_u8.stepped(10, None, true), 255);
    assert_eq!(3_u8.stepped(10, None, false), 0);
    assert_eq!(f32::MAX.stepped(f32::MAX, None, true), f32::MAX);
}

#[test]
fn small_steps_do_not_get_stuck_far_from_the_start() {
    let check = |start: Option<f32>, from: f32, step: f32, up: bool| {
        let mut value = from;
        for count in 1..=150_000 {
            let next = value.stepped(step, start, up);
            let way = f64::from(count) * f64::from(step);
            let wanted = f64::from(from) + if up { way } else { -way };
            let error = (f64::from(next) - wanted).abs();
            assert!(
                error < f64::from(step) / 4.0,
                "{next} after {value}, not {wanted}"
            );
            value = next;
        }
    };
    check(None, 0.0, 0.01, true);
    check(None, 2000.0, 0.01, false);
    check(Some(-700.0), -700.0, 0.01, true);
    check(Some(500.0), 2000.0, 0.01, false);
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Unit {
    Metric,
    Imperial,
    Nautical,
}
use Unit::*;

fn units(unit: &State<Unit>, style: PickerStyle) -> Picker<Unit> {
    Picker::new(unit.clone())
        .option(Metric, "Metric")
        .option(Imperial, "Imperial")
        .option(Nautical, "Nautical")
        .label("Unit")
        .style(style)
}

#[test]
fn a_picker_chooses_by_pointer_keys_and_assistive_technology() {
    for style in [PickerStyle::Segmented, PickerStyle::Radio] {
        let unit = state(Metric);
        let calls = Rc::new(RefCell::new(Vec::new()));
        let log = calls.clone();
        let mut host =
            Host::new(units(&unit, style).on_change(move |unit| log.borrow_mut().push(unit)));
        assert_eq!(host.find(RadioGroup, "Unit").properties.role, RadioGroup);
        host.click(RadioButton, "Nautical");
        assert_eq!(unit.get(), Nautical);
        host.click(RadioButton, "Nautical");
        host.key(KeyCode::Tab);
        assert!(host.key(KeyCode::Left));
        assert_eq!(unit.get(), Imperial);
        assert!(host.key(KeyCode::Home));
        assert!(host.key(KeyCode::Up));
        assert_eq!(unit.get(), Metric, "it does not go around");
        let node = host.find(RadioButton, "Imperial");
        assert_eq!(node.properties.toggled, Some(false));
        assert!(host.act(&node, AccessibilityAction::Activate));
        assert_eq!(
            host.find(RadioButton, "Imperial").properties.toggled,
            Some(true)
        );
        assert_eq!(*calls.borrow(), [Nautical, Imperial, Metric, Imperial]);
    }
}

#[test]
fn the_choice_of_a_segmented_picker_slides() {
    let unit = state(Metric);
    let mut host = Host::new(units(&unit, PickerStyle::Segmented));
    let first = host.screen.clone();
    unit.set(Nautical);
    host.frame();
    assert!(host.pipeline.has_visual_animation());
    assert!(host.tick(60));
    let between = host.screen.clone();
    assert!(host.tick(60));
    assert!(host.tick(1000));
    assert!(!host.pipeline.has_visual_animation());
    assert!(between != first && between != host.screen);
}

#[test]
fn a_picker_that_changes_its_style_shows_the_same_choice() {
    let (unit, style) = (state(Metric), state(PickerStyle::Radio));
    let shown = unit.clone();
    let view = Rebuilt::new(style.clone(), move |style| units(&shown, style));
    let mut host = Host::new(view);
    for (next, chosen) in [
        (PickerStyle::Segmented, Nautical),
        (PickerStyle::Radio, Imperial),
        (PickerStyle::Segmented, Metric),
    ] {
        unit.set(chosen);
        host.frame();
        host.tick(1000);
        style.set(next);
        host.frame();
        assert!(!host.pipeline.has_visual_animation());
        assert!(host.screen == Host::new(units(&unit, next)).screen);
    }
}

#[test]
fn a_picker_can_show_a_menu_and_have_nothing_chosen() {
    let unit = state(Imperial);
    let mut host = Host::new(units(&unit, PickerStyle::Menu).frame_width(200.0));
    let node = host.find(AccessibilityRole::ComboBox, "Unit");
    assert_eq!(node.properties.value, "Imperial");
    host.click_at(node.bounds.center());
    host.key(KeyCode::Down);
    host.key(KeyCode::Enter);
    assert_eq!(unit.get(), Nautical);

    let missing = state(7);
    for style in [
        PickerStyle::Menu,
        PickerStyle::Segmented,
        PickerStyle::Radio,
    ] {
        let picker = Picker::new(missing.clone()).options([(1, "One"), (2, "Two")]);
        let host = Host::new(picker.style(style));
        assert_eq!(missing.get(), 7);
        drop(host);
    }
}

#[test]
fn a_menu_picker_without_a_choice_does_not_name_one() {
    let unit = state(None);
    let options = [(Some(1), "One"), (Some(2), "Two"), (Some(3), "Three")];
    let picker = Picker::new(unit.clone()).options(options).label("Count");
    let mut host = Host::new(picker);
    let value = |host: &Host| {
        let node = host.find(AccessibilityRole::ComboBox, "Count");
        node.properties.value
    };
    assert_eq!(value(&host), "Select…");
    let nothing = host.screen.clone();
    unit.set(Some(3));
    host.frame();
    assert_eq!(value(&host), "Three");
    assert!(host.screen != nothing);
    unit.set(None);
    host.frame();
    assert_eq!(value(&host), "Select…");
    assert!(host.screen == nothing);

    for (key, chosen) in [
        (KeyCode::Down, 1),
        (KeyCode::Up, 3),
        (KeyCode::PageDown, 3),
        (KeyCode::PageUp, 1),
    ] {
        unit.set(None);
        let center = host
            .find(AccessibilityRole::ComboBox, "Count")
            .bounds
            .center();
        host.click_at(center);
        let nodes = host.pipeline.accessibility_tree().nodes;
        let mut options = nodes
            .iter()
            .filter(|node| node.properties.role == AccessibilityRole::ListBoxOption);
        assert!(options.all(|option| option.properties.selected == Some(false)));
        host.key(key);
        host.key(KeyCode::Enter);
        assert_eq!(unit.get(), Some(chosen));
    }
}

#[test]
fn a_disclosure_group_mounts_its_content_only_while_shown() {
    let shown = state(false);
    let view = VStack::new((
        DisclosureGroup::new("Advanced", shown.clone(), Text::new("Inside")),
        Text::new("Below"),
    ));
    let mut host = Host::new(view);
    let is_shown = |host: &Host| {
        let tree = host.pipeline.accessibility_tree();
        tree.nodes
            .iter()
            .any(|node| node.properties.label == "Inside")
    };
    let header = host.find(AccessibilityRole::Button, "Advanced");
    assert_eq!(header.properties.expanded, Some(false));
    assert!(!is_shown(&host));
    let below = host.find(AccessibilityRole::Text, "Below").bounds;
    host.click_at(header.bounds.center());
    assert!(shown.get() && is_shown(&host));
    assert!(host.find(AccessibilityRole::Text, "Below").bounds.top() > below.top() + 10.0);
    host.key(KeyCode::Tab);
    assert!(host.key(KeyCode::Left));
    assert!(!shown.get() && !is_shown(&host));
    assert_eq!(host.find(AccessibilityRole::Text, "Below").bounds, below);
    assert!(host.act(&header, AccessibilityAction::Expand));
    assert!(shown.get());
}

#[test]
fn a_spinner_draws_only_when_its_wheel_has_turned() {
    let mut host = Host::new(HStack::new((Spinner::new(), Text::new("Loading"))));
    let changes = (0..80).filter(|_| host.tick(10)).count();
    assert_eq!(changes, 8, "steps in one turn");
    assert!(host.pipeline.has_visual_animation());
}

#[test]
fn a_rebuild_that_changes_nothing_does_not_draw() {
    let (is_on, count, unit) = (state(true), state(1), state(Metric));
    let mut elements = [
        Checkbox::new("Box", is_on.clone()).create_element(),
        Stepper::new(count.clone()).create_element(),
        Choices(units(&unit, PickerStyle::Radio)).create_element(),
    ];
    let views: [Box<dyn View>; 3] = [
        Box::new(Checkbox::new("Box", is_on)),
        Box::new(Stepper::new(count)),
        Box::new(Choices(units(&unit, PickerStyle::Radio))),
    ];
    for (element, view) in elements.iter_mut().zip(&views) {
        assert!(matches!(
            element.update(view.as_ref()),
            UpdateResult::NoChange
        ));
    }
}

fn day(year: i32, month: u8, day: u8) -> Date {
    Date::new(year, month, day).unwrap()
}

#[test]
fn a_calendar_chooses_days_and_turns_months() {
    let date = state(day(2028, 2, 29));
    let calls = Rc::new(RefCell::new(Vec::new()));
    let log = calls.clone();
    let calendar = Calendar::new(date.clone())
        .range(day(2028, 1, 10)..=day(2028, 4, 5))
        .on_change(move |date| log.borrow_mut().push(date));
    let mut host = Host::new(calendar);
    let button = AccessibilityRole::Button;
    // The week begins on Monday, and that month on a Tuesday.
    let first = host.find(button, "1 Feb 2028").bounds;
    let monday = host.find(button, "7 Feb 2028").bounds;
    assert!(monday.left() < first.left() && monday.top() > first.top());
    host.click(button, "Next month");
    assert_eq!(date.get(), day(2028, 2, 29), "only turned");
    host.click(button, "3 Mar 2028");
    host.click(button, "Next month");
    assert!(host.find(button, "Next month").properties.disabled);
    host.click(button, "6 Apr 2028");
    host.click(button, "Next month");
    assert_eq!(date.get(), day(2028, 3, 3), "not outside the range");
    host.key(KeyCode::Tab);
    for (key, expected) in [
        (KeyCode::Right, day(2028, 3, 4)),
        (KeyCode::Down, day(2028, 3, 11)),
        (KeyCode::PageDown, day(2028, 4, 5)),
        (KeyCode::Up, day(2028, 3, 29)),
        (KeyCode::Home, day(2028, 3, 1)),
        (KeyCode::Left, day(2028, 2, 29)),
        (KeyCode::End, day(2028, 2, 29)),
    ] {
        assert!(host.key(key));
        assert_eq!(date.get(), expected);
        let label = alloc::format!("{} ", expected.day());
        let nodes = host.pipeline.accessibility_tree().nodes;
        let chosen = nodes
            .iter()
            .find(|node| node.properties.selected == Some(true));
        assert!(chosen.unwrap().properties.label.starts_with(&label));
    }
    assert_eq!(calls.borrow().len(), 7);
}

#[test]
fn a_date_picker_opens_a_calendar_until_a_day_is_chosen() {
    use crate::views::rebuilt::Rebuilt;
    let date = state(day(2028, 2, 29));
    // Described anew with every change.
    let bound = date.clone();
    let view = Rebuilt::new(date.clone(), move |_| {
        DatePicker::new(bound.clone())
            .format(CalendarFormat::japanese())
            .label("Due")
    });
    let mut host = Host::new(view);
    let field = |host: &Host| host.find(AccessibilityRole::Button, "Due").properties.value;
    let is_open = |host: &Host| {
        let nodes = host.pipeline.accessibility_tree().nodes;
        nodes.iter().any(|node| node.properties.label == "次の月")
    };
    assert_eq!(field(&host), "2028年2月29日");
    host.click(AccessibilityRole::Button, "Due");
    host.tick(1000);
    assert!(is_open(&host));
    host.key(KeyCode::Tab);
    host.key(KeyCode::Left);
    assert_eq!(date.get(), day(2028, 2, 28));
    assert!(is_open(&host), "the keys only pass by");
    host.click(AccessibilityRole::Button, "2028年2月10日");
    host.tick(1000);
    assert!(!is_open(&host));
    assert_eq!(field(&host), "2028年2月10日");
    let narrow = host
        .find(AccessibilityRole::Button, "Due")
        .bounds
        .size
        .width;
    date.set(day(2028, 12, 28));
    host.tick(16);
    let wide = host
        .find(AccessibilityRole::Button, "Due")
        .bounds
        .size
        .width;
    assert_eq!(wide, narrow, "it had room for this from the start");
    date.set(day(2028, 2, 10));
    host.tick(16);
    host.key(KeyCode::Up);
    assert_eq!(date.get(), day(2028, 2, 11));
}

#[test]
fn a_control_grows_with_its_label() {
    let count = state(1);
    let view = Stepper::new(count.clone()).label(|count| alloc::format!("Count: {count}"));
    let mut host = Host::new(HStack::new((view, Text::new("next"))));
    let next = |host: &Host| host.find(AccessibilityRole::Text, "next").bounds.left();
    let before = next(&host);
    count.set(1_000_000);
    host.frame();
    assert!(next(&host) > before);
    // It does not shrink again, as it can come back while one goes on.
    let most = next(&host);
    count.set(1);
    host.frame();
    assert_eq!(next(&host), most);
}
