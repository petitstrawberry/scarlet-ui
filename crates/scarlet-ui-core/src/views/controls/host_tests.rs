use super::super::tests::{Host, state};
use super::*;
use crate::accessibility::AccessibilityRole;
use crate::color::Color;
use crate::element::{ChildViews, RenderElement, UpdateResult};
use crate::environment::{EnvironmentKey, IsEnabled};
use crate::event::{DragGesture, TouchChange, TouchFrame};
use crate::view::{View, ViewExt};
use crate::views::rebuilt::Rebuilt;
use crate::views::{Drawing, HStack, Rectangle, ScrollView, Spacer, VStack, ZStack};
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};

/// Two parts beside each other that show the state, and a log of what happens.
#[derive(Clone)]
struct Probe {
    log: Rc<RefCell<Vec<String>>>,
    /// How often the content was described.
    described: Rc<Cell<usize>>,
    activates: bool,
    on_key_down: bool,
    repeats: bool,
    specs: Vec<GestureSpec>,
    /// Only the part to the left of this can be hit.
    reach: f32,
}

impl Probe {
    fn new() -> Self {
        Self {
            log: Rc::default(),
            described: Rc::default(),
            activates: true,
            on_key_down: false,
            repeats: false,
            specs: Vec::new(),
            reach: f32::INFINITY,
        }
    }

    fn dragged() -> Self {
        Self {
            activates: false,
            specs: vec![
                GestureSpec::Drag(DragGesture::new().minimum_distance(0.0)),
                GestureSpec::Tap { count: 2 },
            ],
            ..Self::new()
        }
    }

    #[track_caller]
    fn expect(&self, expected: &[&str]) {
        assert_eq!(self.log.take(), expected);
    }
}

struct ProbeBehaviour(Probe);

impl ProbeBehaviour {
    fn note(&self, what: &str) -> bool {
        self.0.log.borrow_mut().push(what.into());
        true
    }
}

impl Behaviour for ProbeBehaviour {
    fn gestures(&self) -> &[GestureSpec] {
        &self.0.specs
    }

    fn gesture(&mut self, gesture: &GestureInput) -> bool {
        match gesture {
            GestureInput::Drag(drag) => self.note(&alloc::format!(
                "{:?} {},{}",
                drag.phase,
                drag.location.x,
                drag.location.y
            )),
            GestureInput::Tap(tap) => self.note(&alloc::format!("tapped {}", tap.count)),
            _ => false,
        }
    }

    fn activates(&self) -> bool {
        self.0.activates
    }

    fn activates_on_key_down(&self) -> bool {
        self.0.on_key_down
    }

    fn activate(&mut self) -> bool {
        self.note("activate")
    }

    fn key(&mut self, event: &KeyEvent) -> bool {
        matches!(event, KeyEvent::Pressed { keycode: key @ (KeyCode::Up | KeyCode::Space), .. }
            if self.note(&alloc::format!("{key:?}")))
    }

    fn accessibility(&self) -> AccessibilityProperties {
        AccessibilityProperties::new(AccessibilityRole::Button)
            .label("Probe")
            .actions(AccessibilityActions::ACTIVATE)
    }

    fn act(&mut self, action: &AccessibilityAction) -> bool {
        *action == AccessibilityAction::Activate && self.activate()
    }

    fn press_repeat(&self) -> Option<(Duration, Duration)> {
        let time = Duration::from_millis(100);
        self.0.repeats.then_some((time, time))
    }

    fn repeat(&self) -> bool {
        self.note("repeat")
    }

    fn interrupted(&mut self) {
        self.note("interrupted");
    }

    fn contains(&self, point: Point, size: Size) -> bool {
        assert_eq!(size, Size::new(80.0, 20.0));
        point.x < self.0.reach
    }
}

fn content(view: &Probe, object: &HostRenderObject<ProbeBehaviour>) -> Box<dyn View> {
    view.described.set(view.described.get() + 1);
    let state = *object.state();
    let part = move || {
        Drawing::of(state, move |ctx, size, state: &HostState| {
            let level = |on: bool, value: f32| if on { value } else { 0.0 };
            let color = Color::rgba_f32(
                level(state.hovered, 0.3) + level(state.pressed, 0.6),
                level(state.focused, 0.3) + level(state.focus_ring, 0.6),
                level(state.enabled, 0.9),
                1.0,
            );
            ctx.fill_rect(crate::geometry::Rect::new(Point::ZERO, size), color);
        })
        .accessibility_label("Part")
    };
    let parts = (part(), part());
    Box::new(HStack::new(parts).spacing(0.0).frame(80.0, 20.0))
}

fn follow(object: &mut HostRenderObject<ProbeBehaviour>, view: &Probe) -> UpdateResult {
    object.behaviour.0 = view.clone();
    object.set_enabled(IsEnabled::current());
    UpdateResult::Updated
}

impl View for Probe {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_child_views(
            self.clone(),
            |view| HostRenderObject::new(ProbeBehaviour(view.clone()), IsEnabled::current()),
            Some(follow),
            ChildViews::Interactive(content),
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Where the probe is in a [`Host`], which leaves a space around its content.
fn at(x: f32) -> Point {
    Point::new(20.0 + x, 30.0)
}

fn host(probe: &Probe) -> Host {
    let row = HStack::new((probe.clone(), Spacer::new()));
    Host::new(VStack::new((row, Spacer::new())))
}

fn move_to(host: &mut Host, at: Point) {
    host.mouse(MouseEvent::Moved { x: at.x, y: at.y });
}

fn touch(host: &mut Host, time: u64, phase: TouchPhase, at: Point) {
    let ns = time * 1_000_000;
    let change = TouchChange::new(0, time, ns, 1, phase, at.x, at.y, None, None);
    let frame = TouchFrame::new(0, time, ns, vec![change]);
    host.pipeline.handle_event(&Event::TouchFrame(frame));
    host.frame();
}

fn send_key(host: &mut Host, keycode: KeyCode, down: bool) -> bool {
    let modifiers = KeyModifiers::empty();
    let used = host.pipeline.handle_event(&Event::Keyboard(if down {
        KeyEvent::Pressed { keycode, modifiers }
    } else {
        KeyEvent::Released { keycode, modifiers }
    }));
    host.frame();
    used
}

fn is_focused(host: &Host) -> bool {
    host.pipeline
        .accessibility_tree()
        .focus
        .eq(&host.find(AccessibilityRole::Button, "Probe").id)
}

#[test]
fn the_content_is_described_when_the_pointer_comes_and_goes_and_not_in_between() {
    let probe = Probe::new();
    let mut host = host(&probe);
    let at_rest = host.screen.clone();
    assert_eq!(probe.described.get(), 1);
    move_to(&mut host, at(10.0));
    assert_eq!(probe.described.get(), 2);
    assert!(host.screen != at_rest);
    // Also on another part of the content.
    for x in [12.0, 30.0, 50.0, 70.0, 20.0] {
        move_to(&mut host, at(x));
    }
    assert_eq!(probe.described.get(), 2);
    move_to(&mut host, at(100.0));
    assert_eq!(probe.described.get(), 3);
    assert!(host.screen == at_rest);
}

#[test]
fn a_press_acts_on_release_unless_the_pointer_left() {
    let probe = Probe::new();
    let mut host = host(&probe);
    move_to(&mut host, at(10.0));
    let hovered = host.screen.clone();
    host.press_at(at(10.0));
    let pressed = host.screen.clone();
    assert!(pressed != hovered);
    probe.expect(&[]);
    host.release_at(at(60.0));
    probe.expect(&["activate"]);
    assert!(is_focused(&host));

    host.press_at(at(10.0));
    move_to(&mut host, at(100.0));
    move_to(&mut host, at(10.0));
    host.release_at(at(10.0));
    probe.expect(&[]);

    host.press_at(at(10.0));
    host.mouse(MouseEvent::ButtonCancelled {
        button: MouseButton::Left,
        x: 30.0,
        y: 30.0,
    });
    host.release_at(at(10.0));
    probe.expect(&[]);
}

#[test]
fn a_finger_taps_within_the_control_and_an_on_click_around_does_not_hear_it() {
    let probe = Probe::new();
    let around = Rc::new(Cell::new(0));
    let clicks = around.clone();
    let mut host = Host::new(VStack::new((
        HStack::new((probe.clone(), Spacer::new())).on_click(move || clicks.set(clicks.get() + 1)),
        Spacer::new(),
    )));
    let at_rest = host.screen.clone();
    touch(&mut host, 1, TouchPhase::Down, at(10.0));
    assert!(host.screen != at_rest);
    // On another part of the content, farther than a finger that taps moves.
    touch(&mut host, 20, TouchPhase::Move, at(70.0));
    touch(&mut host, 40, TouchPhase::Up, at(70.0));
    probe.expect(&["activate"]);

    touch(&mut host, 1000, TouchPhase::Down, at(10.0));
    touch(&mut host, 1020, TouchPhase::Move, at(100.0));
    touch(&mut host, 1040, TouchPhase::Move, at(10.0));
    touch(&mut host, 1060, TouchPhase::Up, at(10.0));
    probe.expect(&[]);
    assert_eq!(around.get(), 0);
}

#[test]
fn return_and_space_act_when_they_come_up_or_go_down() {
    let probe = Probe::new();
    let mut host = host(&probe);
    host.key(KeyCode::Tab);
    assert!(is_focused(&host));
    let focused = host.screen.clone();
    for key in [KeyCode::Space, KeyCode::Enter] {
        assert!(send_key(&mut host, key, true));
        assert!(host.screen != focused);
        assert!(send_key(&mut host, key, true));
        probe.expect(&[]);
        assert!(send_key(&mut host, key, false));
        probe.expect(&["activate"]);
        assert!(host.screen == focused);
    }
    assert!(send_key(&mut host, KeyCode::Up, true));
    probe.expect(&["Up"]);
    assert!(!send_key(&mut host, KeyCode::Down, true));
    // A key that is still down when the focus leaves does nothing.
    send_key(&mut host, KeyCode::Space, true);
    host.press_at(at(100.0));
    assert!(!is_focused(&host));
    send_key(&mut host, KeyCode::Space, false);
    probe.expect(&[]);

    let toggle = Probe {
        on_key_down: true,
        ..Probe::new()
    };
    let mut host = self::host(&toggle);
    host.key(KeyCode::Tab);
    send_key(&mut host, KeyCode::Space, true);
    send_key(&mut host, KeyCode::Space, true);
    toggle.expect(&["activate"]);
    send_key(&mut host, KeyCode::Space, false);
    toggle.expect(&[]);
}

#[test]
fn keys_are_left_to_what_does_not_activate() {
    let probe = Probe::dragged();
    let mut host = host(&probe);
    host.key(KeyCode::Tab);
    assert!(send_key(&mut host, KeyCode::Space, true));
    probe.expect(&["Space"]);
    assert!(!send_key(&mut host, KeyCode::Enter, true));
    assert!(!send_key(&mut host, KeyCode::Enter, false));
    probe.expect(&[]);
}

#[test]
fn a_press_on_the_content_begins_the_drag_of_the_control() {
    let probe = Probe::dragged();
    let mut host = host(&probe);
    host.press_at(at(50.0));
    probe.expect(&["Started 50,10"]);
    let described = probe.described.get();
    move_to(&mut host, at(60.0));
    move_to(&mut host, at(200.0));
    probe.expect(&["Moved 60,10", "Moved 200,10"]);
    assert_eq!(probe.described.get(), described);
    host.release_at(at(200.0));
    probe.expect(&["Ended 200,10"]);
    // The end is shown, together with that the pointer is elsewhere.
    assert_eq!(probe.described.get(), described + 1);

    // A finger taps twice.
    for time in [1000, 1100] {
        touch(&mut host, time, TouchPhase::Down, at(10.0));
        touch(&mut host, time + 20, TouchPhase::Up, at(10.0));
    }
    probe.expect(&["tapped 2"]);
}

#[test]
fn a_disabled_control_is_released_and_hears_nothing() {
    for probe in [Probe::new(), Probe::dragged()] {
        let enabled = state(true);
        let view = {
            let probe = probe.clone();
            Rebuilt::new(enabled.clone(), move |enabled| {
                let row = HStack::new((probe.clone(), Spacer::new()));
                VStack::new((row, Spacer::new())).disabled(!enabled)
            })
        };
        let mut host = Host::new(view);
        host.key(KeyCode::Tab);
        host.press_at(at(10.0));
        probe.log.take();
        enabled.set(false);
        host.frame();
        probe.expect(&["interrupted"]);
        assert!(!is_focused(&host));
        let node = host.find(AccessibilityRole::Button, "Probe");
        assert!(node.properties.disabled);
        let disabled = host.screen.clone();

        host.release_at(at(10.0));
        host.click_at(at(10.0));
        host.key(KeyCode::Tab);
        send_key(&mut host, KeyCode::Space, true);
        assert!(!host.act(&node, AccessibilityAction::Activate));
        probe.expect(&[]);
        assert!(host.screen == disabled);

        enabled.set(true);
        host.frame();
        host.click_at(at(12.0));
        assert!(!probe.log.take().is_empty());
    }
}

#[test]
fn a_control_that_goes_is_told() {
    let shown = state(true);
    let probe = Probe::dragged();
    let view = {
        let probe = probe.clone();
        Rebuilt::new(shown.clone(), move |shown| {
            let row = HStack::new((shown.then(|| probe.clone()), Spacer::new()));
            VStack::new((row, Spacer::new()))
        })
    };
    let mut host = Host::new(view);
    host.press_at(at(10.0));
    probe.expect(&["Started 10,10"]);
    shown.set(false);
    host.frame();
    probe.expect(&["interrupted"]);
    move_to(&mut host, at(20.0));
    host.release_at(at(20.0));
    probe.expect(&[]);
}

#[test]
fn assistive_technology_finds_one_node() {
    let probe = Probe::new();
    let mut host = host(&probe);
    let tree = host.pipeline.accessibility_tree();
    // The window and the control.
    assert_eq!(tree.nodes.len(), 2, "{tree:#?}");
    let node = host.find(AccessibilityRole::Button, "Probe");
    assert!((node.properties.actions).contains(AccessibilityActions::FOCUS));
    assert!(!node.properties.disabled);
    let described = probe.described.get();
    assert!(host.act(&node, AccessibilityAction::Activate));
    probe.expect(&["activate"]);
    assert!(is_focused(&host));
    assert_eq!(probe.described.get(), described + 1);
    assert!(!host.act(&node, AccessibilityAction::Increment));
}

#[test]
fn the_pointer_reaches_what_is_behind_a_part_that_is_not_hit() {
    let probe = Probe {
        reach: 40.0,
        ..Probe::dragged()
    };
    let behind = Rc::new(Cell::new(0));
    let clicks = behind.clone();
    let stack = ZStack::new((
        Rectangle::new()
            .fill(Color::BLUE)
            .on_click(move || clicks.set(clicks.get() + 1)),
        probe.clone(),
    ))
    .frame(80.0, 20.0);
    let mut host = Host::new(VStack::new((
        HStack::new((stack, Spacer::new())),
        Spacer::new(),
    )));
    move_to(&mut host, at(60.0));
    assert_eq!(probe.described.get(), 1);
    host.click_at(at(60.0));
    assert_eq!(behind.get(), 1);
    probe.expect(&[]);
    host.click_at(at(20.0));
    assert_eq!(behind.get(), 1);
    probe.expect(&["Started 20,10", "Ended 20,10"]);
}

#[test]
fn a_press_repeats_while_a_finger_holds_it() {
    let probe = Probe {
        repeats: true,
        ..Probe::new()
    };
    let mut host = host(&probe);
    touch(&mut host, 1, TouchPhase::Down, at(10.0));
    probe.expect(&["repeat"]);
    host.pipeline.advance_animations(Duration::from_millis(120));
    host.pipeline.advance_animations(Duration::from_millis(120));
    probe.expect(&["repeat", "repeat"]);
    touch(&mut host, 300, TouchPhase::Up, at(10.0));
    probe.expect(&[]);
}

#[test]
fn a_finger_that_scrolls_does_not_activate() {
    let probe = Probe::new();
    let long = VStack::new((
        HStack::new((probe.clone(), Spacer::new())),
        Rectangle::new().frame(80.0, 900.0),
    ));
    let mut host = Host::new(ScrollView::new(long));
    touch(&mut host, 1, TouchPhase::Down, at(10.0));
    touch(&mut host, 20, TouchPhase::Move, Point::new(30.0, 25.0));
    touch(&mut host, 40, TouchPhase::Move, Point::new(30.0, 5.0));
    touch(&mut host, 60, TouchPhase::Up, Point::new(30.0, 5.0));
    probe.expect(&[]);
}
