use super::*;
use crate::accessibility::{AccessibilityNode, AccessibilityTree};
use crate::animation::without_animation;
use crate::color::SystemColor;
use crate::event::{FocusEvent, KeyModifiers, WindowEvent};
use crate::pipeline::RenderingPipeline;
use crate::renderer::PresentedFrame;
use crate::state::generate_state_id;
use crate::views::{
    GlassMaterial, Rectangle, ScrollView, Select, SliderRenderObject, Spacer, SurfaceStyle,
    TextField, ToggleRenderObject, Window,
};
use core::cell::{Cell, RefCell};
use core::time::Duration;

#[path = "toast_tests.rs"]
mod toasts;

const WIDTH: usize = 420;
const HEIGHT: usize = 320;

fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

struct Host {
    pipeline: RenderingPipeline,
    screen: Vec<u32>,
}

impl Host {
    fn new(content: impl View + Clone) -> Self {
        Self::with_window(Window::new("Test", content).decorated(false))
    }

    fn with_window<V: View + Clone>(window: Window<V>) -> Self {
        let mut pipeline = RenderingPipeline::new();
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
        Some(
            (0..WIDTH * HEIGHT)
                .map(|index| {
                    buffer
                        .get_pixel((index % WIDTH) as u32, (index / WIDTH) as u32)
                        .unwrap()
                })
                .collect(),
        )
    }

    /// Present, and check that partial repainting left nothing stale.
    fn frame(&mut self) {
        if let Some(screen) = self.snapshot() {
            self.screen = screen;
        }
        self.pipeline.request_redraw();
        let full = self.snapshot().expect("a requested redraw presents");
        let stale = (0..full.len())
            .filter(|index| full[*index] != self.screen[*index])
            .count();
        assert_eq!(stale, 0, "stale pixels");
    }

    fn tick(&mut self, ms: u64) {
        self.pipeline
            .advance_visual_animations(Duration::from_millis(ms));
        self.frame();
    }

    /// Present and let transitions end.
    fn settle(&mut self) {
        self.frame();
        self.tick(1000);
        self.frame();
        assert!(!self.pipeline.has_visual_animation());
    }

    fn key(&mut self, keycode: KeyCode) -> bool {
        let modifiers = KeyModifiers::empty();
        let handled = self.press(keycode);
        self.pipeline
            .handle_event(&Event::Keyboard(KeyEvent::Released { keycode, modifiers }));
        self.settle();
        handled
    }

    fn press(&mut self, keycode: KeyCode) -> bool {
        let modifiers = KeyModifiers::empty();
        let handled = self
            .pipeline
            .handle_event(&Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
        self.settle();
        handled
    }

    fn click_at(&mut self, x: f32, y: f32) {
        let button = MouseButton::Left;
        for event in [
            MouseEvent::Moved { x, y },
            MouseEvent::ButtonPressed {
                button,
                x,
                y,
                click_count: 1,
            },
            MouseEvent::ButtonReleased {
                button,
                x,
                y,
                click_count: 1,
            },
        ] {
            self.pipeline.handle_event(&Event::Mouse(event));
        }
        self.settle();
    }

    fn click(&mut self, label: &str) {
        let center = self.find(AccessibilityRole::Button, label).bounds.center();
        self.click_at(center.x, center.y);
    }

    fn tree(&self) -> AccessibilityTree {
        self.pipeline.accessibility_tree()
    }

    fn named(&self, role: AccessibilityRole, label: &str) -> Option<AccessibilityNode> {
        self.tree()
            .nodes
            .iter()
            .find(|node| node.properties.role == role && node.properties.label == label)
            .cloned()
    }

    fn find(&self, role: AccessibilityRole, label: &str) -> AccessibilityNode {
        self.named(role, label)
            .unwrap_or_else(|| panic!("no {role:?} {label:?} in {:#?}", self.tree()))
    }

    fn has(&self, role: AccessibilityRole, label: &str) -> bool {
        self.named(role, label).is_some()
    }

    fn focused(&self) -> String {
        let tree = self.tree();
        tree.node(tree.focus).unwrap().properties.label.clone()
    }

    fn elements(&self) -> usize {
        fn count(element: &dyn Element) -> usize {
            1 + element
                .children()
                .iter()
                .map(|child| count(child.as_ref()))
                .sum::<usize>()
        }
        count(self.pipeline.element_tree().root().unwrap())
    }
}

use AccessibilityRole::{Alert as AlertRole, Button as ButtonNode, Dialog, Text as TextRole};

type Log = Rc<RefCell<Vec<&'static str>>>;

fn log(log: &Log, entry: &'static str) -> impl Fn() + Clone + 'static + use<> {
    let log = log.clone();
    move || log.borrow_mut().push(entry)
}

fn field(name: &str) -> impl View + Clone + use<> {
    TextField::new(state(String::new()))
        .accessibility_label(name)
        .frame_width(150.0)
}

fn sheet_content() -> impl View + Clone {
    VStack::new((Text::new("Details"), field("Inside"), Button::new("Done")))
        .spacing(8.0)
        .padding(20.0)
}

#[test]
fn a_sheet_fades_in_centered_and_leaves_the_window_as_it_was() {
    let shown = state(false);
    let mut host = Host::new(
        VStack::new((Text::new("Behind"), Spacer::new()))
            .sheet(shown.clone(), sheet_content)
            .presentation_label("Edit"),
    );
    let (before, resting) = (host.screen.clone(), host.elements());

    shown.set(true);
    host.frame();
    assert!(host.pipeline.has_visual_animation());
    assert!(host.screen == before, "it starts invisible");
    host.tick(60);
    let partly = host.screen.clone();
    host.tick(1000);
    assert!(!host.pipeline.has_visual_animation());
    assert!(partly != before && partly != host.screen);

    let panel = host.find(Dialog, "Edit");
    assert!(host.has(TextRole, "Details"));
    assert!(!host.has(TextRole, "Behind"), "covered content is hidden");
    let details = host.find(TextRole, "Details").bounds;
    assert!(details.left() > 100.0 && details.top() > 60.0);
    assert!(panel.bounds.contains(details.center()));
    assert!(
        panel.bounds.left() > 60.0,
        "assistive technology sees the panel"
    );

    shown.set(false);
    host.frame();
    assert!(!host.has(Dialog, "Edit"), "it is gone for users at once");
    host.settle();
    assert!(host.screen == before);
    assert_eq!(host.elements(), resting);
}

#[test]
fn immediate_changes_and_initially_shown_sheets_work() {
    let shown = state(true);
    let mut host = Host::new(Text::new("Behind").sheet(shown.clone(), sheet_content));
    host.settle();
    assert!(host.has(TextRole, "Details"));
    without_animation(|| shown.set(false));
    host.frame();
    assert!(!host.pipeline.has_visual_animation());
    assert!(host.has(TextRole, "Behind"));
    // Changing one's mind before a frame shows nothing.
    shown.set(true);
    shown.set(false);
    host.frame();
    assert!(!host.pipeline.has_visual_animation());
}

#[test]
fn escape_and_outside_clicks_dismiss_unless_disabled() {
    for disabled in [false, true] {
        let (shown, dismissed) = (state(false), Rc::new(Cell::new(0)));
        let counted = dismissed.clone();
        let mut host = Host::new(
            Text::new("Behind")
                .sheet(shown.clone(), sheet_content)
                .on_dismiss(move || counted.set(counted.get() + 1))
                .interactive_dismiss_disabled(disabled),
        );
        for outside in [false, true] {
            shown.set(true);
            host.settle();
            host.click_at(210.0, 160.0);
            assert!(shown.get(), "a click inside the panel");
            if outside {
                host.click_at(8.0, 8.0);
            } else {
                assert!(host.key(KeyCode::Escape));
            }
            assert_eq!(shown.get(), disabled);
            assert_eq!(host.has(TextRole, "Details"), disabled);
        }
        assert_eq!(dismissed.get(), if disabled { 0 } else { 2 });
        shown.set(false);
        host.settle();
        assert_eq!(dismissed.get(), if disabled { 1 } else { 2 });
    }
}

#[test]
fn a_drag_out_of_the_panel_does_not_dismiss() {
    let shown = state(true);
    let mut host = Host::new(Text::new("Behind").sheet(shown.clone(), sheet_content));
    host.settle();
    let button = MouseButton::Left;
    for (from, to) in [((210.0, 160.0), (8.0, 8.0)), ((8.0, 8.0), (210.0, 160.0))] {
        host.pipeline
            .handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
                button,
                x: from.0,
                y: from.1,
                click_count: 1,
            }));
        host.pipeline
            .handle_event(&Event::Mouse(MouseEvent::Moved { x: to.0, y: to.1 }));
        host.pipeline
            .handle_event(&Event::Mouse(MouseEvent::ButtonReleased {
                button,
                x: to.0,
                y: to.1,
                click_count: 1,
            }));
        host.settle();
        assert!(shown.get());
    }
}

#[test]
fn covered_content_gets_no_input() {
    let (shown, keys, clicks) = (state(false), Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (key_count, click_count) = (keys.clone(), clicks.clone());
    let mut host = Host::new(
        Button::new("Behind")
            .on_click(move || click_count.set(click_count.get() + 1))
            .frame(400.0, 300.0)
            .on_key(move |_| {
                key_count.set(key_count.get() + 1);
                false
            })
            .sheet(shown.clone(), sheet_content)
            .interactive_dismiss_disabled(true),
    );
    host.click_at(30.0, 30.0);
    host.key(KeyCode::Down);
    let seen = keys.get();
    assert!(clicks.get() == 1 && seen > 0);

    shown.set(true);
    host.settle();
    host.click_at(30.0, 30.0);
    host.click_at(210.0, 100.0);
    for key in [
        KeyCode::Down,
        KeyCode::Space,
        KeyCode::Escape,
        KeyCode::Enter,
    ] {
        host.key(key);
    }
    assert_eq!((clicks.get(), keys.get()), (1, seen));

    shown.set(false);
    // Input is back before the exit has finished.
    host.frame();
    assert!(host.pipeline.has_visual_animation());
    host.click_at(30.0, 30.0);
    assert_eq!(clicks.get(), 2);
}

#[test]
fn an_open_select_behind_a_modal_takes_no_clicks() {
    let (shown, choice) = (state(false), state(0));
    let mut host = Host::new(
        VStack::new((
            Select::new(
                ["One", "Two", "Three"].map(String::from).to_vec(),
                choice.clone(),
            )
            .frame_width(200.0),
            Spacer::new(),
        ))
        .sheet(shown.clone(), || Text::new("Details").padding(4.0))
        .interactive_dismiss_disabled(true),
    );
    host.click_at(210.0, 12.0);
    shown.set(true);
    host.settle();
    for y in [30.0, 60.0, 90.0] {
        host.click_at(210.0, y);
    }
    assert_eq!(choice.get(), 0);
}

#[test]
fn focus_moves_only_inside_and_returns_afterwards() {
    let shown = state(false);
    let mut host = Host::new(
        VStack::new((field("First"), field("Second"))).sheet(shown.clone(), sheet_content),
    );
    host.key(KeyCode::Tab);
    host.key(KeyCode::Tab);
    assert_eq!(host.focused(), "Second");

    shown.set(true);
    host.settle();
    assert!(host.pipeline.focused_text_input_state().is_none());
    for expected in ["Inside", "Done", "Inside"] {
        host.key(KeyCode::Tab);
        assert_eq!(host.focused(), expected);
    }
    host.pipeline
        .handle_event(&Event::Keyboard(KeyEvent::Char { c: 'x' }));
    host.settle();

    shown.set(false);
    host.settle();
    assert_eq!(host.focused(), "Second");
    assert!(host.pipeline.focused_text_input_state().is_some());
}

#[test]
fn sheets_nest_and_the_latest_is_on_top() {
    let (outer, inner, asking) = (state(false), state(false), state(false));
    let nested = (inner.clone(), asking.clone());
    let mut host = Host::new(
        VStack::new((
            field("Behind").alert(asking.clone(), Alert::new("Sure?")),
            Spacer::new(),
        ))
        .sheet(outer.clone(), move || {
            VStack::new((field("Outer"), Button::new("More")))
                .padding(30.0)
                .sheet(nested.0.clone(), || field("Inner").padding(10.0))
        }),
    );
    host.key(KeyCode::Tab);
    assert_eq!(host.focused(), "Behind");
    outer.set(true);
    host.settle();
    host.key(KeyCode::Tab);
    assert_eq!(host.focused(), "Outer");
    inner.set(true);
    host.settle();
    host.key(KeyCode::Tab);
    assert_eq!(host.focused(), "Inner");
    // Presented from below both, but later.
    asking.set(true);
    host.settle();
    assert!(host.has(AlertRole, "Sure?"));
    assert!(
        host.tree()
            .nodes
            .iter()
            .all(|node| node.properties.role != Dialog)
    );

    host.key(KeyCode::Escape);
    assert!(!asking.get() && inner.get() && outer.get());
    assert_eq!(host.focused(), "Inner");
    // Escape reaches the sheet although the field is focused.
    host.key(KeyCode::Escape);
    assert!(!inner.get() && outer.get());
    assert_eq!(host.focused(), "Outer");
    // Both at once, with the presenter of the inner one inside the outer one.
    inner.set(true);
    host.settle();
    outer.set(false);
    host.frame();
    assert!(
        host.has(TextRole, "Behind") || host.focused() == "Behind",
        "both leave at once"
    );
    host.settle();
    assert_eq!(host.focused(), "Behind");
    outer.set(true);
    host.settle();
    host.key(KeyCode::Tab);
    assert_eq!(host.focused(), "Inner", "its state still asks for it");
}

#[test]
fn alerts_answer_with_buttons_enter_and_escape() {
    let (shown, answers) = (state(false), Log::default());
    let mut host = Host::new(
        Text::new("Behind").alert(
            shown.clone(),
            Alert::new("Save changes?")
                .message("They are lost otherwise.")
                .button(AlertButton::new("Save", log(&answers, "save")))
                .button(AlertButton::destructive(
                    "Discard",
                    log(&answers, "discard"),
                ))
                .button(AlertButton::cancel("Cancel").on_choose(log(&answers, "cancel"))),
        ),
    );
    let answer = |host: &mut Host, how: &dyn Fn(&mut Host)| {
        shown.set(true);
        host.settle();
        assert!(host.has(AlertRole, "Save changes?"));
        assert!(host.has(TextRole, "They are lost otherwise."));
        host.click_at(8.0, 8.0);
        assert!(shown.get(), "clicks outside do not answer");
        how(host);
        assert!(!shown.get() && !host.has(AlertRole, "Save changes?"));
        answers.borrow_mut().drain(..).collect::<Vec<_>>()
    };
    assert_eq!(
        answer(&mut host, &|host| host.click("Discard")),
        ["discard"]
    );
    assert_eq!(answer(&mut host, &|host| host.click("Save")), ["save"]);
    let key = |keycode| move |host: &mut Host| assert!(host.key(keycode));
    assert_eq!(answer(&mut host, &key(KeyCode::Enter)), ["save"]);
    assert_eq!(answer(&mut host, &key(KeyCode::Escape)), ["cancel"]);
    // Focus wins over the default button.
    assert_eq!(
        answer(&mut host, &|host| {
            host.key(KeyCode::Tab);
            host.key(KeyCode::Tab);
            assert_eq!(host.focused(), "Discard");
            host.key(KeyCode::Enter);
        }),
        ["discard"]
    );
}

#[test]
fn enter_never_chooses_a_destructive_button_by_itself() {
    let (shown, answers) = (state(true), Log::default());
    let mut host = Host::new(
        Text::new("Behind").alert(
            shown.clone(),
            Alert::new("Delete?")
                .button(AlertButton::destructive("Delete", log(&answers, "delete")))
                .button(AlertButton::cancel("Cancel")),
        ),
    );
    host.settle();
    let (delete, cancel) = (
        host.find(ButtonNode, "Delete").bounds,
        host.find(ButtonNode, "Cancel").bounds,
    );
    assert_eq!(delete.top(), cancel.top());
    assert!(
        cancel.right() < delete.left(),
        "cancel comes first in a row"
    );
    host.key(KeyCode::Enter);
    assert!(shown.get() && answers.borrow().is_empty());
    host.key(KeyCode::Escape);
    assert!(!shown.get() && answers.borrow().is_empty());
}

#[test]
fn a_held_key_does_not_answer_the_alert_it_opened() {
    let (shown, answers) = (state(false), Log::default());
    let open = shown.clone();
    let mut host = Host::new(Button::new("Ask").on_click(move || open.set(true)).alert(
        shown.clone(),
        Alert::new("Go?").button(AlertButton::new("Go", log(&answers, "go"))),
    ));
    host.key(KeyCode::Tab);
    host.press(KeyCode::Enter);
    if !shown.get() {
        // Some controls act on release.
        shown.set(true);
        host.settle();
    }
    for _ in 0..3 {
        host.press(KeyCode::Enter);
    }
    assert!(shown.get() && answers.borrow().is_empty());
    host.key(KeyCode::Enter);
    assert!(shown.get(), "still the same press");
    host.key(KeyCode::Enter);
    assert!(!shown.get());
    assert_eq!(*answers.borrow(), ["go"]);
}

#[test]
fn an_action_can_present_the_next_modal() {
    let (first, second) = (state(true), state(false));
    let next = second.clone();
    let mut host = Host::new(
        field("Behind")
            .alert(
                first.clone(),
                Alert::new("First").button(AlertButton::new("Next", move || next.set(true))),
            )
            .sheet(second.clone(), sheet_content),
    );
    host.settle();
    host.click("Next");
    assert!(!first.get() && host.has(TextRole, "Details"));
    assert!(host.has(Dialog, "") && !host.has(AlertRole, "First"));
    host.key(KeyCode::Escape);
    assert!(!second.get() && !host.has(TextRole, "Details"));
}

#[test]
fn items_supply_the_content_and_are_cleared() {
    let (item, file) = (state(None::<u32>), state(None::<String>));
    let mut host = Host::new(
        Text::new("Behind")
            .sheet_item(item.clone(), |id| {
                Text::new(alloc::format!("Item {id}")).padding(20.0)
            })
            .alert_item(file.clone(), |name| {
                Alert::new(alloc::format!("Delete {name}?"))
            }),
    );
    item.set(Some(7));
    host.settle();
    assert!(host.has(TextRole, "Item 7"));
    item.set(Some(8));
    host.settle();
    assert!(host.has(TextRole, "Item 8") && !host.has(TextRole, "Item 7"));
    host.key(KeyCode::Escape);
    assert_eq!(item.get(), None);
    file.set(Some("a.txt".into()));
    host.settle();
    assert!(host.has(AlertRole, "Delete a.txt?"));
    host.click("OK");
    assert_eq!(file.get(), None);
}

/// Rebuilds its content, with the count in the sheet, when `count` changes.
#[derive(Clone)]
struct Counting {
    count: State<u32>,
    shown: State<bool>,
    present: State<bool>,
    typed: State<String>,
}

impl View for Counting {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(crate::element::ComponentElement::new_with_builder(
            self.clone(),
            |view| {
                let count = view.count.get();
                let typed = view.typed.clone();
                if view.present.get() {
                    Box::new(Text::new("Behind").sheet(view.shown.clone(), move || {
                        VStack::new((
                            Text::new(alloc::format!("Count {count}")),
                            TextField::new(typed.clone())
                                .accessibility_label("Typed")
                                .frame_width(120.0),
                        ))
                        .padding(20.0)
                    }))
                } else {
                    Box::new(Text::new("Nothing to present"))
                }
            },
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.count, &self.present]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[test]
fn a_shown_sheet_updates_in_place_and_goes_with_its_presenter() {
    let view = Counting {
        count: state(1),
        shown: state(true),
        present: state(true),
        typed: state(String::new()),
    };
    let mut host = Host::new(view.clone());
    host.settle();
    host.key(KeyCode::Tab);
    assert_eq!(host.focused(), "Typed");
    let focus = host.tree().focus;
    view.count.set(2);
    host.settle();
    assert!(host.has(TextRole, "Count 2"));
    assert_eq!(host.tree().focus, focus, "the same field keeps focus");

    view.present.set(false);
    host.settle();
    assert!(host.has(TextRole, "Nothing to present"));
    assert!(!host.has(TextRole, "Count 2"));
    host.key(KeyCode::Escape);
    assert!(view.shown.get(), "the sheet no longer takes keys");
}

#[test]
fn a_sheet_escapes_clips_and_fits_the_window() {
    let shown = state(true);
    let rows = (0..40)
        .map(|index| Text::new(alloc::format!("Row {index}")))
        .collect::<Vec<_>>();
    let presenter = Text::new("Behind")
        .sheet(shown.clone(), move || {
            ScrollView::new(VStack::new(rows.clone())).frame_width(2000.0)
        })
        .presentation_label("Big");
    let mut host = Host::new(ScrollView::new(presenter).frame(60.0, 20.0));
    host.settle();
    let panel = |host: &Host| {
        fn find(element: &dyn Element, origin: Point) -> Option<Rect> {
            let position = element.position();
            let origin = Point::new(origin.x + position.x, origin.y + position.y);
            if let Some(layer) = element
                .render_object()
                .and_then(|object| object.as_any().downcast_ref::<ModalLayerRenderObject>())
                && layer.scrim.is_none()
            {
                return Some(Rect::from_xywh(
                    origin.x + layer.panel.left(),
                    origin.y + layer.panel.top(),
                    layer.panel.size.width,
                    layer.panel.size.height,
                ));
            }
            element
                .children()
                .iter()
                .find_map(|child| find(child.as_ref(), origin))
        }
        find(host.pipeline.element_tree().root().unwrap(), Point::ZERO).unwrap()
    };
    assert_eq!(panel(&host), Rect::from_xywh(16.0, 16.0, 388.0, 288.0));
    host.pipeline.resize(Size::new(300.0, 200.0));
    host.pipeline.render_with_damage();
    assert_eq!(panel(&host), Rect::from_xywh(16.0, 16.0, 268.0, 168.0));
}

#[test]
fn the_title_bar_stays_usable() {
    let shown = state(true);
    let mut host = Host::with_window(Window::new(
        "Test",
        Text::new("Behind").sheet(shown.clone(), sheet_content),
    ));
    host.settle();
    let close = host.find(ButtonNode, "Close").bounds.center();
    let button = MouseButton::Left;
    let (x, y) = (close.x, close.y);
    for event in [
        MouseEvent::ButtonPressed {
            button,
            x,
            y,
            click_count: 1,
        },
        MouseEvent::ButtonReleased {
            button,
            x,
            y,
            click_count: 1,
        },
    ] {
        host.pipeline.handle_event(&Event::Mouse(event));
    }
    let events = host.pipeline.take_emitted_events();
    assert!(
        matches!(events[..], [Event::Window(WindowEvent::CloseRequested)]),
        "{events:?}"
    );
    assert!(shown.get());
}

#[test]
fn presenters_that_present_nothing_cost_nothing() {
    let count = state(0);
    let view = {
        let shown = state(false);
        Text::new("Behind").sheet(shown, sheet_content)
    };
    let mut host = Host::new(view);
    assert_eq!(
        host.pipeline
            .element_tree()
            .root()
            .map(|root| root.modal_start()),
        Some(0)
    );
    count.set(1);
    assert!(!host.pipeline.has_dirty());
    host.pipeline.handle_event(&Event::Focus(FocusEvent::Lost));
    host.frame();
}

#[test]
fn quick_reopening_revives_the_leaving_sheet() {
    let shown = state(true);
    let mut host = Host::new(Text::new("Behind").sheet(shown.clone(), sheet_content));
    host.settle();
    let (open, elements) = (host.screen.clone(), host.elements());
    shown.set(false);
    host.frame();
    host.tick(60);
    shown.set(true);
    host.settle();
    assert!(host.screen == open);
    assert_eq!(host.elements(), elements);
}

#[test]
fn an_input_panel_moves_the_sheet_but_not_the_dimming() {
    let mut host = Host::new(Text::new("Behind").sheet(state(true), sheet_content));
    host.settle();
    host.pipeline
        .handle_event(&Event::Keyboard(KeyEvent::Pressed {
            keycode: KeyCode::Tab,
            modifiers: KeyModifiers::empty(),
        }));
    let window = host.pipeline.element_tree_mut().root_mut().unwrap();
    window.handle_event(
        &Event::TabletPresentationChanged { active: true },
        Phase::Target,
    );
    let tops = |window: &dyn Element| {
        window
            .children()
            .iter()
            .map(|child| child.position().y)
            .collect::<Vec<_>>()
    };
    assert_eq!(tops(window.as_ref()), [0.0; 3]);
    let covered = Some(Rect::from_xywh(0.0, 100.0, WIDTH as f32, 220.0));
    let caret = Some(Rect::from_xywh(200.0, 160.0, 1.0, 20.0));
    assert!(window.avoid_input_occlusion(covered, caret, true));
    assert_eq!(tops(window.as_ref()), [-80.0, 0.0, -80.0]);
    assert!(window.avoid_input_occlusion(None, None, false));
    assert_eq!(tops(window.as_ref()), [0.0; 3]);
}

/// Describes its content anew when one of the states changes.
struct Reading<T: Clone + 'static, const N: usize>(
    [State<T>; N],
    Rc<dyn Fn([T; N]) -> Box<dyn View>>,
);

impl<T: Clone + 'static, const N: usize> Clone for Reading<T, N> {
    fn clone(&self) -> Self {
        Self(self.0.clone(), self.1.clone())
    }
}

impl<T: Clone + 'static, const N: usize> View for Reading<T, N> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(crate::element::ComponentElement::new_with_builder(
            self.clone(),
            |view| (view.1)(view.0.each_ref().map(|state| state.get())),
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        self.0.iter().map(|state| state as _).collect()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn popover_host(shown: &State<bool>, alignment: Alignment, edge: Option<Edge>) -> Host {
    let open = shown.clone();
    let mut anchored = Button::new("Open")
        .on_click(move || open.set(true))
        .frame(80.0, 28.0)
        .popover(shown.clone(), || {
            Button::new("Inside").frame(100.0, 60.0).padding(10.0)
        })
        .presentation_label("Options");
    if let Some(edge) = edge {
        anchored = anchored.popover_edge(edge);
    }
    Host::new(
        anchored
            .frame(WIDTH as f32, HEIGHT as f32)
            .content_alignment(alignment),
    )
}

#[test]
fn a_popover_sits_beside_its_view_and_inside_the_window() {
    let window = Rect::new(Point::ZERO, Size::new(WIDTH as f32, HEIGHT as f32));
    for (alignment, edge, expected) in [
        (Alignment::Center, None, Edge::Bottom),
        (Alignment::Center, Some(Edge::Top), Edge::Top),
        (Alignment::Center, Some(Edge::Leading), Edge::Leading),
        (Alignment::Center, Some(Edge::Trailing), Edge::Trailing),
        // Without room there, the other side is used.
        (Alignment::BottomTrailing, None, Edge::Top),
        (Alignment::TopLeading, Some(Edge::Top), Edge::Bottom),
        (Alignment::TopLeading, Some(Edge::Leading), Edge::Trailing),
        (
            Alignment::BottomTrailing,
            Some(Edge::Trailing),
            Edge::Leading,
        ),
    ] {
        let shown = state(false);
        let mut host = popover_host(&shown, alignment, edge);
        let before = host.screen.clone();
        let anchor = host.find(ButtonNode, "Open").bounds;
        shown.set(true);
        host.settle();
        let panel = host.find(Dialog, "Options").bounds;
        let gap = match expected {
            Edge::Top => anchor.top() - panel.bottom(),
            Edge::Bottom => panel.top() - anchor.bottom(),
            Edge::Leading => anchor.left() - panel.right(),
            Edge::Trailing => panel.left() - anchor.right(),
        };
        let case = (alignment, edge, anchor, panel);
        assert!((gap - ANCHOR_GAP).abs() <= 0.5, "{case:?}");
        assert!(panel.left() >= 8.0 && panel.top() >= 8.0, "{case:?}");
        assert!(panel.right() <= window.right() - 8.0, "{case:?}");
        assert!(panel.bottom() <= window.bottom() - 8.0, "{case:?}");
        // The window is not dimmed.
        assert_eq!(host.screen[WIDTH * 160 + 2], before[WIDTH * 160 + 2]);
        shown.set(false);
        host.settle();
        assert!(host.screen == before);
    }
}

#[test]
fn a_popover_takes_input_until_dismissed() {
    let shown = state(false);
    let mut host = popover_host(&shown, Alignment::TopLeading, None);
    host.click("Open");
    assert!(shown.get());
    assert!(!host.has(ButtonNode, "Open"));
    host.key(KeyCode::Tab);
    assert_eq!(host.focused(), "Inside");
    host.click("Inside");
    assert!(shown.get());
    host.key(KeyCode::Escape);
    assert!(!shown.get());
    shown.set(true);
    host.settle();
    host.click_at(400.0, 300.0);
    assert!(!shown.get());
}

#[test]
fn a_popover_follows_its_view() {
    let (shown, above, inset) = (state(true), state(20.0f32), state(0.0f32));
    let mut host = Host::new(Reading(
        [above.clone(), inset.clone()],
        Rc::new(move |[height, shift]: [f32; 2]| {
            Box::new(VStack::new((
                Text::new("Above").frame(100.0, height),
                Button::new("Open")
                    .frame(80.0, 28.0)
                    .popover(shown.clone(), || Text::new("Hint").padding(10.0))
                    .presentation_label("Options")
                    .offset(shift, 0.0),
                Spacer::new(),
            )))
        }),
    ));
    host.settle();
    let first = host.find(Dialog, "Options").bounds;
    above.set(70.0);
    host.settle();
    let second = host.find(Dialog, "Options").bounds;
    assert_eq!(second.top() - first.top(), 50.0);
    inset.set(40.0);
    host.settle();
    let third = host.find(Dialog, "Options").bounds;
    assert_eq!(third.left() - second.left(), 40.0);
}

fn rest(host: &mut Host, x: f32, y: f32) {
    host.pipeline
        .handle_event(&Event::Mouse(MouseEvent::Moved { x, y }));
    host.settle();
}

fn wait(host: &mut Host) {
    std::thread::sleep(Duration::from_millis(15));
    crate::schedule::run_due();
    host.settle();
}

#[test]
fn a_tooltip_appears_when_the_pointer_rests_and_takes_no_input() {
    let presses = Rc::new(Cell::new(0));
    let counted = presses.clone();
    let mut host = Host::new(
        VStack::new((
            Button::new("First")
                .on_click(move || counted.set(counted.get() + 1))
                .frame(120.0, 30.0)
                .help("Explains the first"),
            Button::new("Second")
                .frame(120.0, 30.0)
                .help("Explains the second"),
            Button::new("Third").frame(120.0, 30.0),
            Spacer::new(),
        ))
        .spacing(4.0),
    );
    let first = host.find(ButtonNode, "First");
    assert_eq!(first.properties.hint, "Explains the first");
    let resting = host.elements();
    let at = |host: &Host, label: &str| {
        let center = host.find(ButtonNode, label).bounds.center();
        (center.x, center.y)
    };
    let (x, y) = at(&host, "First");
    rest(&mut host, x, y);
    assert_eq!(host.elements(), resting, "not at once");
    wait(&mut host);
    assert!(host.elements() > resting);
    assert!(host.has(ButtonNode, "Third"), "nothing is covered");

    // The next one follows without the wait, below the pointer as well.
    let shown = host.screen.clone();
    let (x, y) = at(&host, "Second");
    rest(&mut host, x, y);
    crate::schedule::run_due();
    host.settle();
    assert!(host.elements() > resting && host.screen != shown);

    let (x, y) = at(&host, "Third");
    rest(&mut host, x, y);
    assert_eq!(host.elements(), resting);

    // A click acts, and the tooltip does not return while the pointer stays.
    let (x, y) = at(&host, "First");
    rest(&mut host, x, y);
    wait(&mut host);
    assert!(host.elements() > resting);
    host.click_at(x, y);
    assert_eq!(presses.get(), 1);
    wait(&mut host);
    assert_eq!(host.elements(), resting);

    // So does a key before it appeared.
    let (x, y) = at(&host, "Second");
    rest(&mut host, x, y);
    host.key(KeyCode::Down);
    wait(&mut host);
    assert_eq!(host.elements(), resting);
}

#[test]
fn the_innermost_help_answers_and_goes_away_with_its_view() {
    let present = state(true);
    let mut host = Host::new(Reading(
        [present.clone()],
        Rc::new(|[present]: [bool; 1]| {
            Box::new(VStack::new((
                present.then(|| {
                    VStack::new((Button::new("Inner").help("Inner help"),))
                        .padding(20.0)
                        .help("Outer help")
                }),
                Spacer::new(),
            )))
        }),
    ));
    let resting = host.elements();
    let inner = host.find(ButtonNode, "Inner").bounds.center();
    rest(&mut host, inner.x, inner.y);
    wait(&mut host);
    let one = host.elements();
    assert!(one > resting);
    present.set(false);
    host.settle();
    assert!(host.elements() < resting);
    wait(&mut host);
    assert!(host.elements() < resting);
}

/// Black and white stripes behind a sheet, 20 pixels wide.
fn over_stripes() -> Host {
    let stripes = (0..WIDTH / 20).map(|index| -> Box<dyn View> {
        let color = [Color::BLACK, Color::WHITE][index % 2];
        Box::new(Rectangle::new().fill(color).frame_width(20.0))
    });
    let content = HStack::new(stripes.collect::<Vec<_>>())
        .spacing(0.0)
        .sheet(state(true), || Spacer::new().frame(200.0, 160.0));
    let mut host = Host::new(content);
    host.settle();
    host
}

/// The darkest and the lightest gray in the middle of the window.
fn shades(host: &Host) -> (u32, u32) {
    let row = &host.screen[HEIGHT / 2 * WIDTH..][WIDTH / 2 - 60..WIDTH / 2 + 60];
    let grays = row.iter().map(|pixel| pixel >> 8 & 255);
    (grays.clone().min().unwrap(), grays.max().unwrap())
}

#[test]
fn panels_are_glass_that_blurs_what_is_behind() {
    let host = over_stripes();
    let (dark, light) = shades(&host);
    assert!(light < 250, "something shines through: {light}");
    // The dimmed stripes themselves are 0 and 194. The tint alone would leave
    // 78 of that.
    assert!(light - dark < 65, "but not the stripes: {dark}..{light}");
    assert!(dark > 150, "it stays light: {dark}");
}

#[test]
fn panels_can_be_solid_and_change_while_they_are_shown() {
    let style = state(0_usize);
    let choice = style.clone();
    let shown = state(true);
    #[derive(Clone)]
    struct Chooser(State<usize>, State<bool>);
    impl View for Chooser {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(crate::element::ComponentElement::new_with_builder(
                self.clone(),
                |view| {
                    let styles = [
                        SurfaceStyle::solid(Color::rgb(90u8, 90u8, 90u8)),
                        SurfaceStyle::solid(SystemColor::Surface),
                        SurfaceStyle::bubble_glass()
                            .material(GlassMaterial::panel().tint(Color::BLACK)),
                    ];
                    Box::new(
                        Text::new("Behind")
                            .sheet(view.1.clone(), || Spacer::new().frame(200.0, 160.0))
                            .panel_style(styles[view.0.get()]),
                    )
                },
            ))
        }
        fn listenables(&self) -> Vec<&dyn Listenable> {
            vec![&self.0]
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }
    let mut host = Host::new(Chooser(style, shown));
    host.settle();
    assert_eq!(shades(&host), (90, 90));
    for (index, gray) in [(1, 255), (2, 0), (0, 90)] {
        choice.set(index);
        host.settle();
        assert_eq!(shades(&host), (gray, gray), "style {index}");
    }
}

/// WCAG relative luminance.
fn luminance(color: Color) -> f32 {
    let linear = |channel: f32| {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
}

#[test]
fn text_on_glass_is_legible_over_the_colors_of_a_window() {
    use crate::color::ColorScheme;
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let environment = Values::default().with_color_scheme(scheme);
        let _scope = environment.enter();
        let palette = ColorPalette::current();
        let tint = GlassMaterial::panel().tint;
        let over = |top: Color, below: Color| {
            let mix = |a: f32, b: f32| a * top.a + b * (1.0 - top.a);
            Color::rgb(
                mix(top.r, below.r),
                mix(top.g, below.g),
                mix(top.b, below.b),
            )
        };
        let contrast = |text: Color, behind: Color| {
            let channels = |color: Color| {
                [
                    color.r * color.a,
                    color.g * color.a,
                    color.b * color.a,
                    color.a,
                ]
            };
            let [r, g, b, _] = crate::glass::glass_material(channels(tint), channels(behind), 1.0);
            let (a, b) = (luminance(text), luminance(Color::rgb(r, g, b)));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        let corners = (0..8_u8).map(|bits| {
            let channel = |bit: u8| f32::from(bits >> bit & 1);
            Color::rgb(channel(0), channel(1), channel(2))
        });
        for behind in corners {
            // A picture may be as dark as the text. That is the price of
            // seeing something through the glass.
            let text = contrast(palette.text_primary(), behind);
            assert!(text >= 3.0, "{scheme:?} over {behind:?}: {text}");
        }
        for behind in [
            palette.background(),
            palette.background_secondary(),
            palette.background_tertiary(),
            palette.surface(),
        ] {
            // Sheets and alerts dim what they cover.
            for behind in [behind, over(palette.overlay(), behind)] {
                let text = contrast(palette.text_primary(), behind);
                assert!(text >= 7.0, "{scheme:?} over {behind:?}: {text}");
                let text = contrast(palette.text_secondary(), behind);
                assert!(text >= 4.5, "{scheme:?} over {behind:?}: {text}");
            }
        }
    }
}

#[test]
fn a_long_message_of_an_alert_wraps() {
    let height = |message: &str| {
        let alert = Alert::new("Title").message(message);
        let mut host = Host::new(Text::new("Base").alert(state(true), alert));
        host.settle();
        host.find(AlertRole, "Title").bounds.size.height
    };
    let line = height("Short");
    assert!(height(&"Quite a few words that need more room. ".repeat(4)) > line + 30.0);
}

/// What a renderer without blur shows of the thumb and of what is around it.
#[test]
fn the_thumbs_of_controls_stand_out_in_the_dark() {
    use crate::color::ColorScheme;
    use crate::renderer::{PaintCommand, PaintContext};
    let _scope = Values::default()
        .with_color_scheme(ColorScheme::Dark)
        .enter();
    let card = ColorPalette::current().surface();
    let controls: [(&str, Box<dyn crate::element::ElementRenderObject>); 4] = [
        ("off", Box::new(ToggleRenderObject::new(false))),
        ("on", Box::new(ToggleRenderObject::new(true))),
        (
            "low",
            Box::new(SliderRenderObject::new(0.0, 0.0, 1.0, false)),
        ),
        (
            "high",
            Box::new(SliderRenderObject::new(1.0, 0.0, 1.0, false)),
        ),
    ];
    for (name, control) in &controls {
        let mut ctx = PaintContext::new();
        control.paint(&mut ctx, Point::ZERO);
        let mut behind = card;
        let mut thumb = None;
        for command in ctx.commands() {
            match command {
                PaintCommand::FillRoundedRect { color, .. } => behind = color.blend_over(behind),
                PaintCommand::BackdropFilterRoundedRect { tint, .. } => thumb = Some(*tint),
                _ => {}
            }
        }
        let face = thumb.expect(name).blend_over(behind);
        for (place, around) in [("track", behind), ("card", card)] {
            let (a, b) = (luminance(face), luminance(around));
            let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
            assert!(contrast >= 3.0, "{name} on its {place}: {contrast}");
        }
    }
}
