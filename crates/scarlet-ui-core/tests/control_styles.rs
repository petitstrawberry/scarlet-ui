//! How buttons and toggles look and act, with styles of the application and
//! without.
use scarlet_ui_core::{
    accessibility::{AccessibilityAction, AccessibilityActionRequest, AccessibilityNode},
    event::*,
    generate_state_id,
    pipeline::RenderingPipeline,
    prelude::*,
    renderer::{PaintCommand, PresentedFrame},
    views::{ButtonRenderObject, ToggleRenderObject},
};
use std::cell::{Cell, RefCell};
use std::fmt::Write;
use std::rc::Rc;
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

const SIDE: u32 = 360;
const LEFT: MouseButton = MouseButton::Left;

/// A window with the view in its corner.
struct Host {
    pipeline: RenderingPipeline,
    pixels: Vec<u32>,
    /// Whether the last frame presented anything.
    drew: bool,
    time: u64,
}

impl Host {
    fn new(view: impl View + Clone + 'static) -> Self {
        let corner = VStack::new((HStack::new((view, Spacer::new())), Spacer::new()));
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("Test", corner.spacing(0.0))
                .decorated(false)
                .shadow(false)
                .size(Size::new(SIDE as f32, SIDE as f32))
                .create_element(),
        );
        pipeline.layout_initial();
        let mut host = Self {
            pipeline,
            pixels: Vec::new(),
            drew: false,
            time: 0,
        };
        host.frame();
        host.frame();
        host
    }

    fn present(&mut self) -> bool {
        let PresentedFrame::Cpu { buffer, .. } = self.pipeline.render_for_present().unwrap() else {
            return false;
        };
        assert_eq!((buffer.width(), buffer.height()), (SIDE, SIDE));
        self.pixels.clear();
        self.pixels.extend_from_slice(buffer.as_slice());
        true
    }

    fn frame(&mut self) {
        self.drew = self.present();
        // Where the focus went is only known at the end of a frame.
        self.present();
        let shown = self.pixels.clone();
        self.pipeline.request_redraw();
        self.present();
        assert!(shown == self.pixels, "something old is left");
    }

    fn pixel(&self, x: u32, y: u32) -> [u8; 3] {
        let [b, g, r, _] = self.pixels[(y * SIDE + x) as usize].to_le_bytes();
        [r, g, b]
    }

    fn tick(&mut self, ms: u64) {
        self.time += ms;
        let elapsed = Duration::from_millis(ms);
        self.pipeline.advance_animations(elapsed);
        self.frame();
    }

    fn send(&mut self, event: Event) -> bool {
        let used = self.pipeline.handle_event(&event);
        self.frame();
        used
    }

    fn move_to(&mut self, x: f32, y: f32) {
        self.send(Event::Mouse(MouseEvent::Moved { x, y }));
    }

    fn press(&mut self, x: f32, y: f32) {
        self.move_to(x, y);
        self.send(Event::Mouse(MouseEvent::ButtonPressed {
            button: LEFT,
            x,
            y,
            click_count: 1,
        }));
    }

    fn release(&mut self, x: f32, y: f32) {
        self.send(Event::Mouse(MouseEvent::ButtonReleased {
            button: LEFT,
            x,
            y,
            click_count: 1,
        }));
    }

    fn touch(&mut self, phase: TouchPhase, x: f32, y: f32) {
        self.time += 1;
        let ns = self.time * 1_000_000;
        let change = TouchChange::new(0, self.time, ns, 1, phase, x, y, None, None);
        let frame = TouchFrame::new(0, self.time, ns, vec![change]);
        self.send(Event::TouchFrame(frame));
    }

    fn key(&mut self, keycode: KeyCode, down: bool) -> bool {
        let modifiers = KeyModifiers::empty();
        self.send(Event::Keyboard(if down {
            KeyEvent::Pressed { keycode, modifiers }
        } else {
            KeyEvent::Released { keycode, modifiers }
        }))
    }

    fn controls(&self) -> Vec<AccessibilityNode> {
        let tree = self.pipeline.accessibility_tree();
        let mut nodes = tree.nodes.clone();
        nodes.retain(|node| {
            let role = node.properties.role;
            matches!(role, AccessibilityRole::Button | AccessibilityRole::Switch)
        });
        nodes
    }

    fn act(&mut self, node: &AccessibilityNode, action: AccessibilityAction) -> bool {
        let request = AccessibilityActionRequest::new(node.id, action);
        let used = self.pipeline.perform_accessibility_action(&request);
        self.frame();
        used
    }
}

/// The standard look, drawn as a style of the application.
#[derive(Clone, PartialEq)]
struct Same;

impl ButtonStyle for Same {
    fn body(&self, button: ButtonStyleConfig) -> Box<dyn View> {
        Box::new(button.automatic())
    }
}

impl ToggleStyle for Same {
    fn body(&self, toggle: ToggleStyleConfig) -> Box<dyn View> {
        Box::new(toggle.automatic())
    }
}

type Log = Rc<RefCell<Vec<String>>>;

/// One of each kind of button and toggle, and the switch that disables some.
fn everything(log: &Log) -> (impl View + Clone + use<>, State<bool>) {
    let note = |what: &'static str| {
        let log = log.clone();
        move || log.borrow_mut().push(what.into())
    };
    let ms = Duration::from_millis;
    let (on, enabled) = (state(true), state(true));
    let switched = log.clone();
    let buttons = VStack::new((
        Button::new("Click")
            .on_click(note("click"))
            .frame(100.0, 28.0),
        Button::new("Repeat")
            .on_click(note("repeat"))
            .repeat_while_pressed(ms(100), ms(50))
            .frame(100.0, 28.0),
        // Its clicks are for the view around it.
        Button::new("Around")
            .frame(100.0, 28.0)
            .on_click(note("around")),
        Button::new("Off").on_click(note("off")).enabled(false),
        Button::icon_only(Icon::Settings)
            .on_click(note("icon"))
            .draggable("icon".to_string()),
    ));
    let toggle = Toggle::new(on)
        .on_change(move |on| switched.borrow_mut().push(format!("switched {on}")))
        .accessibility_label("Switch");
    let toggles = VStack::new((toggle, Toggle::new(state(false)).enabled(false)));
    let view = Rebuilding(
        enabled.clone(),
        Rc::new(move |enabled| {
            let all = HStack::new((buttons.clone(), toggles.clone()));
            AnyView::new(all.disabled(!enabled))
        }),
    );
    (view, enabled)
}

/// Describes its content anew when a state changes.
#[derive(Clone)]
struct Rebuilding<T: Clone + 'static>(State<T>, Rc<dyn Fn(T) -> AnyView>);

impl<T: Clone + 'static> View for Rebuilding<T> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(scarlet_ui_core::ComponentElement::new_with_builder(
            self.clone(),
            |view| Box::new((view.1)(view.0.get())),
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.0]
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

struct Random(u32);

impl Random {
    fn below(&mut self, end: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 % end
    }
}

/// The same input leads to the same pixels, callbacks and accessibility.
#[test]
fn a_style_changes_nothing_but_the_look() {
    let mut used = 0;
    for seed in 1..=2 {
        let (plain_log, log) = (Log::default(), Log::default());
        let (view, enabled) = everything(&plain_log);
        let mut plain = Host::new(view);
        let (view, styled_enabled) = everything(&log);
        let mut styled = Host::new(view.button_style(Same).toggle_style(Same));
        assert!(plain.pixels == styled.pixels);
        let centers: Vec<Point> = (plain.controls().iter())
            .map(|node| node.bounds.center())
            .collect();
        assert_eq!(centers.len(), 7);

        let mut random = Random(seed * 77_377);
        let (mut at, mut held, mut finger) = (Point::ZERO, false, false);
        let (mut on_toggle, mut down) = (false, 0);
        let mut history = Vec::new();
        for _ in 0..120 {
            let near = centers[random.below(7) as usize];
            let mut to = |random: &mut Random| {
                let off = |random: &mut Random| random.below(24) as f32 - 12.0;
                at = Point::new(near.x + off(random), near.y + off(random));
                at
            };
            // A finger that rests begins a drag. The styles see that in the
            // next frame, so the motion is not the same.
            let what = if finger && plain.time - down > 200 {
                6
            } else {
                random.below(15)
            };
            let key = [KeyCode::Space, KeyCode::Enter, KeyCode::Tab][random.below(3) as usize];
            let Point { x, y } = if matches!(what, 0 | 2 | 4 | 5) {
                to(&mut random)
            } else {
                at
            };
            let ms = 10 + random.below(if finger { 50 } else { 150 }) as u64;
            let node = random.below(7) as usize;
            history.push(format!("{what} at {x},{y} {key:?} {ms} {node}"));
            let mut did = [&mut plain, &mut styled].map(|host| match what {
                0 if !finger && !on_toggle => {
                    host.move_to(x, y);
                    true
                }
                1 | 2 if !held && !finger => {
                    host.press(x, y);
                    true
                }
                3 if held => {
                    host.release(x, y);
                    true
                }
                4 if !held && !finger => {
                    host.touch(TouchPhase::Down, x, y);
                    true
                }
                5 if finger => {
                    host.touch(TouchPhase::Move, x, y);
                    true
                }
                6 | 7 if finger => {
                    host.touch(TouchPhase::Up, x, y);
                    true
                }
                8 => host.key(key, true),
                9 => host.key(key, false),
                10 => {
                    host.key(key, true);
                    host.tick(8);
                    host.key(key, false)
                }
                11 => {
                    let nodes = host.controls();
                    host.act(&nodes[node], AccessibilityAction::Activate)
                }
                12 if ms < 30 => host.send(Event::Focus(FocusEvent::Lost)),
                13 if ms < 60 => host.key(KeyCode::Escape, true),
                _ => {
                    host.tick(ms);
                    true
                }
            });
            match what {
                1 | 2 if !finger && !held => {
                    held = true;
                    // The standard toggle still looks hovered when the pointer
                    // leaves it held down, a style is told that it left.
                    let away = |center: &Point| (center.x - x).abs() + (center.y - y).abs() > 40.0;
                    on_toggle = !centers[5..].iter().all(away);
                }
                3 => (held, on_toggle) = (false, false),
                4 if !held && !finger => (finger, down) = (true, plain.time),
                6 | 7 => finger = false,
                14 if ms < 60 && !held && !finger => {
                    // A standard button would still wait for the end of a key.
                    for key in [KeyCode::Enter, KeyCode::Space] {
                        plain.key(key, false);
                        styled.key(key, false);
                    }
                    for state in [&enabled, &styled_enabled] {
                        state.set(!state.get());
                    }
                    // And it only looks hovered once the pointer comes back.
                    plain.move_to(150.0, 150.0);
                    styled.move_to(150.0, 150.0);
                }
                _ => {}
            }
            plain.tick(8);
            styled.tick(8);
            let history = || history.join("\n");
            assert_eq!(did[0], did[1], "used, seed {seed}\n{}", history());
            did[0] = plain.pixels == styled.pixels;
            assert!(did[0], "pixels, seed {seed}\n{}", history());
            assert_eq!(*plain_log.borrow(), *log.borrow(), "{}", history());
            for (a, b) in plain.controls().iter().zip(styled.controls()) {
                assert_eq!(a.properties, b.properties, "{}", history());
                assert_eq!(a.bounds, b.bounds);
            }
        }
        used += log.borrow().len();
    }
    assert!(used > 0);
}

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const BLACK: [u8; 3] = [0, 0, 0];

/// A square whose red, green and blue say something about the control.
fn square(red: bool, green: bool, blue: bool) -> impl View + Clone {
    let level = |on: bool| if on { 1.0 } else { 0.0 };
    let color = Color::rgba_f32(level(red), level(green), level(blue), 1.0);
    Rectangle::new().fill(color).frame(40.0, 40.0)
}

/// Draws what it is told. The number is only there to tell styles apart.
#[derive(Clone)]
struct Lamp(u32, Rc<Cell<u32>>);

impl Lamp {
    fn new(number: u32) -> Self {
        Self(number, Rc::default())
    }
}

impl PartialEq for Lamp {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl ButtonStyle for Lamp {
    fn body(&self, button: ButtonStyleConfig) -> Box<dyn View> {
        self.1.set(self.1.get() + 1);
        let dim = if button.enabled { 1.0 } else { 0.5 };
        Box::new(square(button.pressed, button.focus_ring, self.0 == 1).opacity(dim))
    }
}

impl ToggleStyle for Lamp {
    fn body(&self, toggle: ToggleStyleConfig) -> Box<dyn View> {
        self.1.set(self.1.get() + 1);
        Box::new(square(toggle.pressed, toggle.is_on, false))
    }
}

fn counting() -> (Rc<Cell<u32>>, impl Fn() + Clone) {
    let count = Rc::new(Cell::new(0));
    let counted = count.clone();
    (count, move || counted.set(counted.get() + 1))
}

#[test]
fn a_style_draws_what_is_done_to_the_button() {
    let (clicks, click) = counting();
    let lamp = Lamp::new(0);
    let mut host = Host::new(
        Button::new("Lamp")
            .on_click(click)
            .button_style(lamp.clone()),
    );
    assert_eq!(host.pixel(20, 20), BLACK);
    assert_eq!(lamp.1.replace(0), 1);

    host.press(20.0, 20.0);
    assert_eq!(host.pixel(20, 20), RED);
    host.move_to(100.0, 20.0);
    assert_eq!(host.pixel(20, 20), BLACK);
    host.release(100.0, 20.0);
    assert_eq!(clicks.get(), 0);
    host.press(20.0, 20.0);
    host.release(20.0, 20.0);
    assert_eq!((host.pixel(20, 20), clicks.take()), (BLACK, 1));

    // Moving about on it is no news.
    lamp.1.set(0);
    host.move_to(21.0, 20.0);
    host.tick(500);
    assert!(!host.drew && lamp.1.get() == 0);

    host.key(KeyCode::Tab, true);
    assert_eq!(host.pixel(20, 20), GREEN);
    host.key(KeyCode::Enter, true);
    assert_eq!((host.pixel(20, 20), clicks.get()), ([255, 255, 0], 0));
    host.key(KeyCode::Enter, false);
    assert_eq!((host.pixel(20, 20), clicks.take()), (GREEN, 1));

    host.touch(TouchPhase::Down, 20.0, 20.0);
    assert_eq!(host.pixel(20, 20), RED);
    host.touch(TouchPhase::Up, 20.0, 20.0);
    assert_eq!((host.pixel(20, 20), clicks.take()), (BLACK, 1));
    // One that leaves does not press it.
    host.touch(TouchPhase::Down, 20.0, 20.0);
    host.touch(TouchPhase::Move, 20.0, 100.0);
    host.touch(TouchPhase::Up, 20.0, 100.0);
    assert_eq!((host.pixel(20, 20), clicks.get()), (BLACK, 0));
}

#[test]
fn a_toggle_with_a_style_acts_on_the_key_and_shows_what_others_set() {
    let on = state(false);
    let changes = Log::default();
    let log = changes.clone();
    let toggle =
        Toggle::new(on.clone()).on_change(move |on| log.borrow_mut().push(format!("{on}")));
    let mut host = Host::new(toggle.toggle_style(Lamp::new(0)));
    let toggled = |host: &Host| host.controls()[0].properties.toggled;
    assert_eq!((host.pixel(20, 20), toggled(&host)), (BLACK, Some(false)));
    host.press(20.0, 20.0);
    assert_eq!(host.pixel(20, 20), RED);
    host.release(20.0, 20.0);
    assert_eq!((host.pixel(20, 20), toggled(&host)), (GREEN, Some(true)));
    host.key(KeyCode::Space, true);
    assert_eq!(host.pixel(20, 20), BLACK);
    host.key(KeyCode::Space, false);
    assert_eq!(changes.take(), ["true", "false"]);
    on.set(true);
    host.frame();
    assert_eq!((host.pixel(20, 20), toggled(&host)), (GREEN, Some(true)));
    assert!(changes.take().is_empty());
}

/// Which look the control has.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    None,
    Lamp(u32),
    Automatic,
}

fn with_look(look: Look, view: impl View + Clone + 'static) -> AnyView {
    match look {
        Look::None => AnyView::new(view),
        Look::Lamp(number) => {
            let lamp = Lamp::new(number);
            AnyView::new(view.button_style(lamp.clone()).toggle_style(lamp))
        }
        Look::Automatic => {
            let view = view.button_style(AutomaticButtonStyle);
            AnyView::new(view.toggle_style(AutomaticToggleStyle))
        }
    }
}

#[test]
fn another_style_shows_at_once_and_interrupts_nothing() {
    let look = state(0);
    let (clicks, click) = counting();
    let view = Rebuilding(
        look.clone(),
        Rc::new(move |number| {
            let button = Button::new("Lamp").on_click(click.clone());
            with_look(Look::Lamp(number), button)
        }),
    );
    let mut host = Host::new(view);
    host.press(20.0, 20.0);
    look.set(1);
    host.frame();
    assert_eq!(host.pixel(20, 20), [255, 0, 255]);
    host.release(20.0, 20.0);
    assert_eq!((host.pixel(20, 20), clicks.take()), (BLUE, 1));
    host.key(KeyCode::Tab, true);
    look.set(0);
    host.frame();
    assert_eq!(host.pixel(20, 20), GREEN);
    host.key(KeyCode::Space, true);
    host.key(KeyCode::Space, false);
    assert_eq!(clicks.get(), 1);
}

#[test]
fn a_style_that_comes_or_goes_leaves_the_focus() {
    let look = state(Look::None);
    let (clicks, click) = counting();
    let content = Rebuilding(
        look.clone(),
        Rc::new(move |look| {
            let button = Button::new("Lamp").on_click(click.clone());
            with_look(look, button)
        }),
    );
    let mut host = Host::new(content);
    let mut press = |host: &mut Host| {
        host.key(KeyCode::Enter, true);
        host.key(KeyCode::Enter, false);
        clicks.take()
    };
    host.key(KeyCode::Tab, true);
    assert_eq!(press(&mut host), 1);
    for (next, color) in [
        (Look::Automatic, None),
        (Look::Lamp(1), Some([0, 255, 255])),
        (Look::Automatic, None),
    ] {
        look.set(next);
        host.frame();
        assert!(color.is_none_or(|color| host.pixel(20, 20) == color));
        assert_eq!(press(&mut host), 1);
    }
}

#[test]
fn a_style_described_again_draws_nothing() {
    let round = state(0);
    let lamp = Lamp::new(0);
    let styled = lamp.clone();
    let view = Rebuilding(
        round.clone(),
        Rc::new(move |_| {
            let on = State::new(StateId::new(u32::MAX), true);
            let both = HStack::new((Button::new("Lamp"), Toggle::new(on)));
            let inside = HStack::new((Button::new("Plain"),)).button_style(AutomaticButtonStyle);
            let all = HStack::new((both, inside));
            AnyView::new(
                all.button_style(styled.clone())
                    .toggle_style(styled.clone()),
            )
        }),
    );
    let mut host = Host::new(view);
    lamp.1.set(0);
    for next in 1..4 {
        round.set(next);
        host.frame();
        assert!(!host.drew);
    }
}

/// Draws a square that fades from one state to the next.
#[derive(Clone, PartialEq)]
struct Fading;

impl ButtonStyle for Fading {
    fn body(&self, button: ButtonStyleConfig) -> Box<dyn View> {
        let color = if button.pressed {
            AdaptiveColor::from(Color::WHITE)
        } else {
            AdaptiveColor::new(Color::BLACK, Color::rgb(0, 0, 255))
        };
        Box::new(Spacer::new().frame(40.0, 40.0).background(color).animation(
            Animation::linear(Duration::from_millis(100)),
            button.pressed,
        ))
    }
}

#[test]
fn a_style_moves_from_one_state_to_the_next_and_follows_the_scheme_at_once() {
    let scheme = state(ColorScheme::Light);
    let view = Rebuilding(
        scheme.clone(),
        Rc::new(|scheme| {
            let button = Button::new("Lamp").button_style(Fading);
            AnyView::new(button.color_scheme(scheme))
        }),
    );
    let mut host = Host::new(view);
    assert_eq!(host.pixel(20, 20), BLACK);
    host.press(20.0, 20.0);
    let mut last = host.pixel(20, 20)[0];
    for _ in 0..4 {
        host.tick(20);
        let next = host.pixel(20, 20)[0];
        assert!(next > last && next < 255, "{last} {next}");
        last = next;
    }
    // It turns around where it is.
    host.release(20.0, 20.0);
    let turned = host.pixel(20, 20)[0];
    assert!(turned.abs_diff(last) < 60 && turned > 0, "{last} {turned}");
    host.tick(50);
    assert!(host.pixel(20, 20)[0] < turned);
    host.tick(200);
    assert_eq!(host.pixel(20, 20), BLACK);
    host.tick(200);
    assert!(!host.drew);

    scheme.set(ColorScheme::Dark);
    host.frame();
    assert_eq!(host.pixel(20, 20), BLUE);
}

#[test]
fn a_new_title_is_shown_and_announced() {
    /// As wide as the title is long.
    #[derive(Clone, PartialEq)]
    struct Long;
    impl ButtonStyle for Long {
        fn body(&self, button: ButtonStyleConfig) -> Box<dyn View> {
            let width = button.label.title().len() as f32 * 10.0;
            Box::new(Rectangle::new().fill(Color::BLACK).frame(width, 40.0))
        }
    }
    let title = state("Two");
    let view = Rebuilding(
        title.clone(),
        Rc::new(|title| AnyView::new(Button::new(title).button_style(Long))),
    );
    let mut host = Host::new(view);
    for next in ["Two", "Longer", "One"] {
        title.set(next);
        host.frame();
        let button = &host.controls()[0];
        assert_eq!(button.properties.label, next);
        assert_eq!(button.bounds.size.width, next.len() as f32 * 10.0);
    }
}

#[test]
fn a_label_takes_the_colors_of_the_button_first() {
    #[derive(Clone, PartialEq)]
    struct Bare;
    impl ButtonStyle for Bare {
        fn body(&self, button: ButtonStyleConfig) -> Box<dyn View> {
            Box::new(button.label.color(Color::rgb(0, 0, 255)))
        }
    }
    let shown = |button: Button| {
        let host = Host::new(button.icon_size(IconSize::ExtraLarge).button_style(Bare));
        let all = (0..60).flat_map(|y| (0..60).map(move |x| (x, y)));
        all.map(|(x, y)| host.pixel(x, y))
            .filter(|color| [RED, BLUE].contains(color))
            .fold([0, 0], |[red, blue], color| {
                [red + (color == RED) as u32, blue + (color == BLUE) as u32]
            })
    };
    let icon = Button::icon_only(Icon::Settings);
    let [red, blue] = shown(icon.clone());
    assert!(red == 0 && blue > 0);
    let [red, blue] = shown(icon.text_color(Color::rgb(255, 0, 0)));
    assert!(red > 0 && blue == 0);
}

#[test]
fn styles_leave_the_buttons_of_the_library_alone() {
    let lamp = Lamp::new(0);
    let asking = state(false);
    let alert = Alert::new("Sure?")
        .button(AlertButton::cancel("No"))
        .button(AlertButton::new("Yes", || {}));
    let header = Button::new("Header").header_style();
    let plain = Button::new("Plain").button_style(AutomaticButtonStyle);
    let view = VStack::new((header, plain)).alert(asking.clone(), alert);
    let mut host = Host::new(view.button_style(lamp.clone()));
    assert_eq!(host.controls().len(), 2);
    asking.set(true);
    host.frame();
    host.tick(1000);
    let labels = host
        .controls()
        .into_iter()
        .map(|node| node.properties.label);
    assert_eq!(labels.collect::<Vec<_>>(), ["No", "Yes"]);
    assert_eq!(lamp.1.get(), 0);
}

/// Draws the button with a function.
#[derive(Clone)]
struct With(Rc<dyn Fn(ButtonStyleConfig) -> Box<dyn View>>);

impl PartialEq for With {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl ButtonStyle for With {
    fn body(&self, button: ButtonStyleConfig) -> Box<dyn View> {
        (self.0)(button)
    }
}

/// A button that is drawn by the function, and how often it was clicked.
fn drawn_by(
    body: impl Fn(ButtonStyleConfig) -> Box<dyn View> + 'static,
) -> (Rc<Cell<u32>>, impl View + Clone) {
    let (clicks, click) = counting();
    let button = Button::new("Lamp").on_click(click);
    (clicks, button.button_style(With(Rc::new(body))))
}

#[test]
fn a_style_can_draw_another_view_while_the_button_is_held() {
    let (clicks, view) = drawn_by(|button| {
        let dark = square(false, false, false);
        if button.pressed {
            Box::new(square(true, false, false))
        } else {
            Box::new(dark.padding(0.0))
        }
    });
    let mut host = Host::new(view);
    host.press(20.0, 20.0);
    assert_eq!(host.pixel(20, 20), RED);
    host.release(20.0, 20.0);
    assert_eq!((host.pixel(20, 20), clicks.take()), (BLACK, 1));
    host.touch(TouchPhase::Down, 20.0, 20.0);
    assert_eq!(host.pixel(20, 20), RED);
    host.touch(TouchPhase::Up, 20.0, 20.0);
    assert_eq!((host.pixel(20, 20), clicks.take()), (BLACK, 1));
    // A finger that leaves lets go of it.
    host.touch(TouchPhase::Down, 20.0, 20.0);
    host.touch(TouchPhase::Move, 20.0, 100.0);
    host.touch(TouchPhase::Up, 20.0, 100.0);
    assert_eq!((host.pixel(20, 20), clicks.take()), (BLACK, 0));
}

#[test]
fn a_press_at_the_edge_counts_although_the_content_shrinks() {
    let (clicks, view) = drawn_by(|button| {
        let scale = if button.pressed { 0.5 } else { 1.0 };
        Box::new(square(false, true, false).scale_effect(scale))
    });
    let mut host = Host::new(view);
    host.press(2.0, 2.0);
    host.move_to(2.0, 3.0);
    assert_eq!(host.pixel(20, 20), GREEN);
    host.release(2.0, 3.0);
    assert_eq!(clicks.take(), 1);
}

#[test]
fn controls_and_text_in_a_style_do_not_get_its_look_or_its_press() {
    // A button in the style is a standard one, and not drawn by the style.
    let drawn = Rc::new(Cell::new(0));
    let count = drawn.clone();
    let (_, view) = drawn_by(move |button| {
        count.set(count.get() + 1);
        Box::new(Button::new(button.label.title()))
    });
    Host::new(view);
    assert_eq!(drawn.get(), 1);

    // The user can select the text around, but not the title.
    let (clicks, view) = drawn_by(|button| {
        let title = Text::new(button.label.title().to_string());
        Box::new(title.padding(10.0))
    });
    let mut host = Host::new(view.text_selection(true));
    host.press(16.0, 18.0);
    host.release(16.0, 18.0);
    assert_eq!(clicks.take(), 1);
}

#[test]
fn a_container_does_not_pass_the_focus_to_a_button_in_it() {
    let asks = state(false);
    let (clicks, click) = counting();
    let view = Rebuilding(
        asks.clone(),
        Rc::new(move |asks| {
            let button = Button::new("Delete").on_click(click.clone());
            if asks {
                AnyView::new(HStack::new((button,)))
            } else {
                AnyView::new(Toggle::new(State::new(StateId::new(u32::MAX), false)))
            }
        }),
    );
    let mut host = Host::new(view);
    host.key(KeyCode::Tab, true);
    asks.set(true);
    host.frame();
    host.key(KeyCode::Enter, true);
    host.key(KeyCode::Enter, false);
    assert_eq!(clicks.get(), 0);
}
