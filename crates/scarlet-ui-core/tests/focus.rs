//! `FocusState` and the modifiers `focused` and `initial_focus`, through the
//! whole pipeline. What is typed tells which field has the focus.
use scarlet_ui_core::accessibility::{
    AccessibilityAction, AccessibilityActionRequest, AccessibilityRole,
};
use scarlet_ui_core::{event::*, generate_state_id, pipeline::RenderingPipeline, prelude::*};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Field {
    A,
    B,
    C,
    Panel,
    Row(usize),
}
use Field::{A, B, C, Panel, Row};

fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

const WIDTH: f32 = 300.0;
const HEIGHT: f32 = 400.0;

/// A window of 300 by 400 with the view in its upper left corner.
struct Host {
    pipeline: RenderingPipeline,
    now: u64,
}

impl Host {
    fn new(view: impl View + Clone + 'static) -> Self {
        let content = (view.frame(WIDTH, HEIGHT)).content_alignment(Alignment::TopLeading);
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("Test", content)
                .decorated(false)
                .shadow(false)
                .size(Size::new(WIDTH, HEIGHT))
                .create_element(),
        );
        pipeline.layout_initial();
        let mut host = Self { pipeline, now: 1 };
        host.rest();
        host
    }

    fn frame(&mut self) {
        let _ = self.pipeline.render_for_present().unwrap();
    }

    /// Frames until nothing changes, of which there are few.
    #[track_caller]
    fn rest(&mut self) {
        self.frame();
        for _ in 0..3 {
            if !self.pipeline.has_dirty() {
                return;
            }
            self.frame();
        }
        assert!(!self.pipeline.has_dirty(), "the focus comes to rest");
    }

    fn send(&mut self, event: Event) -> bool {
        self.pipeline.handle_event(&event)
    }

    fn press(&mut self, keycode: KeyCode) {
        let modifiers = KeyModifiers::empty();
        self.send(Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
        self.send(Event::Keyboard(KeyEvent::Released { keycode, modifiers }));
    }

    fn write(&mut self, c: char) {
        self.send(Event::Keyboard(KeyEvent::Char { c }));
    }

    /// Without a frame.
    fn click(&mut self, x: f32, y: f32) {
        let (button, click_count) = (MouseButton::Left, 1);
        self.send(Event::Mouse(MouseEvent::Moved { x, y }));
        self.send(Event::Mouse(MouseEvent::ButtonPressed {
            button,
            click_count,
            x,
            y,
        }));
        self.send(Event::Mouse(MouseEvent::ButtonReleased {
            button,
            click_count,
            x,
            y,
        }));
    }

    fn click_line(&mut self, line: usize) {
        self.click(100.0, LINE * (line as f32 + 0.5));
        self.rest();
    }

    /// Without a frame.
    fn tap(&mut self, x: f32, y: f32) {
        for phase in [TouchPhase::Down, TouchPhase::Up] {
            self.now += 10;
            let ns = self.now * 1_000_000;
            let change = TouchChange::new(0, self.now, ns, 1, phase, x, y, None, None);
            self.send(Event::TouchFrame(TouchFrame::new(
                0,
                self.now,
                ns,
                vec![change],
            )));
        }
    }

    fn scroll(&mut self, by: f32) {
        self.send(Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -by,
            x: 100.0,
            y: 100.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        }));
        self.rest();
    }

    fn edits(&self) -> bool {
        self.pipeline.focused_text_input_state().is_some()
    }

    /// The caret or the edge of the field that has the focus.
    fn caret(&self) -> Rect {
        self.pipeline
            .focused_text_input_state()
            .expect("a field has the focus")
            .cursor_rect
    }
}

const LINE: f32 = 40.0;

/// One line of a form.
fn line(view: impl View + Clone + 'static) -> AnyView {
    AnyView::new(view.frame(200.0, LINE))
}

/// Lines below each other, each `LINE` high.
fn lines(lines: Vec<AnyView>) -> VStack<Vec<AnyView>> {
    VStack::new(lines).spacing(0.0)
}

/// Two fields with a text each, and the focus of both.
#[derive(Clone)]
struct Form {
    a: State<String>,
    b: State<String>,
    c: State<String>,
    focus: FocusState<Field>,
}

impl Form {
    fn new() -> Self {
        Self {
            a: state(String::new()),
            b: state(String::new()),
            c: state(String::new()),
            focus: FocusState::new(),
        }
    }

    fn text(&self, field: Field) -> &State<String> {
        match field {
            A => &self.a,
            B => &self.b,
            _ => &self.c,
        }
    }

    fn field(&self, field: Field) -> AnyView {
        line(TextField::new(self.text(field).clone()).focused(self.focus.on(field)))
    }

    fn set(&self, field: impl Into<Option<Field>>) -> impl Fn() + Clone + 'static {
        let (focus, field) = (self.focus.clone(), field.into());
        move || focus.set(field)
    }

    /// The field that has the focus and says so, found by typing into it.
    #[track_caller]
    fn check(&self, host: &mut Host, expected: Option<Field>) {
        assert_eq!(self.focus.get(), expected, "what is reported");
        for text in [&self.a, &self.b, &self.c] {
            text.set(String::new());
        }
        host.write('x');
        let typed = [A, B, C]
            .into_iter()
            .find(|field| !self.text(*field).get().is_empty());
        assert_eq!(typed, expected, "where the keys go");
        host.rest();
    }
}

/// Describes its content from a state.
#[derive(Clone)]
struct Live<T: Clone + 'static> {
    state: State<T>,
    content: Rc<dyn Fn(T) -> AnyView>,
}

fn live<T: Clone, V: View + Clone + 'static>(
    state: &State<T>,
    content: impl Fn(T) -> V + 'static,
) -> Live<T> {
    Live {
        state: state.clone(),
        content: Rc::new(move |value| AnyView::new(content(value))),
    }
}

impl<T: Clone + 'static> View for Live<T> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(
            scarlet_ui_core::element::ComponentElement::new_with_builder(
                self.clone(),
                |view: &Self| Box::new((view.content)(view.state.get())),
            ),
        )
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.state]
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[test]
fn the_value_is_read_set_and_shared() {
    let focus = FocusState::new();
    assert_eq!(focus.get(), None);
    let (a, b, all) = (focus.on(A), focus.on(B), focus.binding());
    let calls = Arc::new(Mutex::new(0));
    let count = calls.clone();
    focus.subscribe_any(Arc::new(move || *count.lock().unwrap() += 1));
    focus.set(A);
    assert!(focus.is(&A) && a.get() && !b.get());
    assert_eq!(all.get(), Some(A));
    focus.set(A);
    focus.set(Some(A));
    assert_eq!(
        *calls.lock().unwrap(),
        1,
        "the same value again is no change"
    );
    b.set(false);
    assert!(focus.is(&A), "a loss of another field changes nothing");
    b.set(true);
    assert_eq!(focus.clone().get(), Some(B));
    focus.set(None);
    assert_eq!(all.get(), None);
    assert_eq!(FocusState::starting_at(Row(3)).get(), Some(Row(3)));
    assert_eq!(FocusState::<Field>::default().get(), None);
    assert_eq!(focus.clone(), focus);
    assert_ne!(FocusState::<Field>::default(), focus);
}

#[test]
fn the_value_follows_click_tab_shortcut_and_accessibility() {
    let form = Form::new();
    let focus = form.focus.clone();
    let host = &mut Host::new(lines(vec![
        form.field(A),
        form.field(B),
        line(
            Slider::new(state(0.0))
                .keyboard_shortcut(Shortcut::primary('g'))
                .focused(focus.on(C)),
        ),
    ]));
    form.check(host, None);
    host.click_line(1);
    form.check(host, Some(B));
    host.press(KeyCode::Tab);
    host.rest();
    assert_eq!(focus.get(), Some(C));
    host.click_line(0);
    form.check(host, Some(A));
    host.send(Event::Keyboard(KeyEvent::Pressed {
        keycode: KeyCode::Char('g'),
        modifiers: KeyModifiers {
            control: cfg!(not(target_os = "macos")),
            super_key: cfg!(target_os = "macos"),
            ..KeyModifiers::empty()
        },
    }));
    host.rest();
    assert_eq!(focus.get(), Some(C), "a shortcut moves the focus");

    let nodes = host.pipeline.accessibility_tree().nodes;
    let field = (nodes.iter())
        .find(|node| node.properties.role == AccessibilityRole::TextField)
        .expect("the first field");
    let request = AccessibilityActionRequest::new(field.id, AccessibilityAction::Focus);
    host.pipeline.perform_accessibility_action(&request);
    host.rest();
    form.check(host, Some(A));
    host.click(250.0, 350.0);
    host.rest();
    form.check(host, None);
}

#[test]
fn setting_the_value_moves_the_focus_before_the_next_key() {
    let form = Form::new();
    let host = &mut Host::new(lines(vec![form.field(A), form.field(B)]));
    form.focus.set(B);
    host.rest();
    form.check(host, Some(B));
    // Without a frame in between.
    form.focus.set(A);
    form.check(host, Some(A));
    form.focus.set(None);
    host.write('y');
    assert_eq!(form.a.get(), "x");
    host.rest();
    form.check(host, None);
    assert!(!host.edits());
}

#[test]
fn moving_between_fields_never_reads_none() {
    let form = Form::new();
    let host = &mut Host::new(lines(vec![form.field(A), form.field(B)]));
    host.click_line(0);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (log, focus) = (seen.clone(), Mutex::new(form.focus.clone()));
    form.focus.subscribe_any(Arc::new(move || {
        log.lock().unwrap().push(focus.lock().unwrap().get());
    }));
    host.click_line(1);
    host.press(KeyCode::Tab);
    host.rest();
    form.focus.set(B);
    host.rest();
    assert_eq!(
        *seen.lock().unwrap(),
        [Some(B), Some(A), Some(B)],
        "one change each"
    );
}

#[test]
fn a_field_that_a_handler_inserts_gets_the_focus_in_that_frame() {
    let form = Form::new();
    let shown = state(false);
    let content = form.clone();
    let view = live(&shown, move |shown| {
        let mut all = vec![content.field(A)];
        if shown {
            all.push(content.field(B));
        }
        lines(all)
    });
    let host = &mut Host::new(view);
    host.click_line(0);
    form.focus.set(B);
    host.rest();
    // Nothing shows it yet. The field that had the focus gave it up.
    assert_eq!(form.focus.get(), Some(B));
    assert!(!host.edits());
    form.focus.set(A);
    host.rest();
    form.check(host, Some(A));

    shown.set(true);
    form.focus.set(B);
    host.frame();
    assert!(host.edits());
    form.check(host, Some(B));

    // Removing it clears the value.
    shown.set(false);
    host.rest();
    form.check(host, None);
}

#[test]
fn a_disabled_field_waits_until_it_is_enabled() {
    for click in [false, true] {
        let form = Form::new();
        let disabled = state(true);
        let content = form.clone();
        let host = &mut Host::new(lines(vec![
            form.field(A),
            line(live(&disabled, move |disabled| {
                content.field(B).disabled(disabled)
            })),
            form.field(C),
        ]));
        host.click_line(0);
        form.focus.set(B);
        host.rest();
        assert_eq!(form.focus.get(), Some(B));
        assert!(!host.edits());
        if click {
            host.click_line(2);
            assert_eq!(form.focus.get(), Some(C), "a person moved on");
        }
        disabled.set(false);
        host.rest();
        form.check(host, Some(if click { C } else { B }));
        if !click {
            // Disabled again, it loses the focus for good.
            disabled.set(true);
            host.rest();
            assert_eq!(form.focus.get(), None);
            disabled.set(false);
            host.rest();
            form.check(host, None);
        }
    }
}

#[test]
fn a_click_on_nothing_withdraws_a_request_that_waits() {
    let form = Form::new();
    let (disabled, wanted) = (state(true), state(false));
    let (text, asks) = (form.a.clone(), wanted.clone());
    let host = &mut Host::new(live(&disabled, move |disabled| {
        lines(vec![line(
            TextField::new(text.clone())
                .disabled(disabled)
                .focused(asks.clone()),
        )])
    }));
    for click in [true, false] {
        disabled.set(true);
        host.rest();
        wanted.set(true);
        host.rest();
        assert!(wanted.get());
        if click {
            host.click(250.0, 350.0);
            assert!(!wanted.get());
            // The same can be asked for again at once.
            wanted.set(true);
            host.click(250.0, 350.0);
            host.rest();
            assert!(wanted.get(), "this one was not tried before the click");
            wanted.set(false);
        }
        disabled.set(false);
        host.rest();
        assert_eq!(host.edits(), !click);
        assert_eq!(wanted.get(), !click);
    }
}

#[test]
fn a_field_behind_a_sheet_waits_and_wins_when_the_sheet_closes() {
    let (form, shown, in_sheet) = (Form::new(), state(false), state(String::new()));
    let sheet_focus = FocusState::new();
    let (text, inner) = (in_sheet.clone(), sheet_focus.clone());
    let view = lines(vec![form.field(A), form.field(B)]).sheet(shown.clone(), move || {
        TextField::new(text.clone())
            .focused(inner.on(1))
            .frame(150.0, LINE)
    });
    let host = &mut Host::new(view);
    host.click_line(0);

    // Asked for in the handler that opens the sheet.
    sheet_focus.set(1);
    shown.set(true);
    host.frame();
    assert!(host.edits());
    host.write('s');
    assert_eq!(in_sheet.get(), "s");
    host.rest();
    assert_eq!(form.focus.get(), None, "the focus is in the sheet");

    // Without a request the focus returns, and the values follow.
    shown.set(false);
    host.rest();
    host.pipeline
        .advance_animations(std::time::Duration::from_secs(2));
    host.rest();
    form.check(host, Some(A));
    assert_eq!(sheet_focus.get(), None);

    // A request waits, and comes before what had the focus.
    shown.set(true);
    sheet_focus.set(1);
    host.rest();
    form.focus.set(B);
    host.rest();
    host.write('t');
    assert_eq!(in_sheet.get(), "st");
    shown.set(false);
    host.rest();
    host.pipeline
        .advance_animations(std::time::Duration::from_secs(2));
    host.rest();
    form.check(host, Some(B));
}

#[test]
fn an_alert_leaves_the_focus_to_the_field_that_its_button_asks_for() {
    let (form, shown) = (Form::new(), state(false));
    let alert = Alert::new("Wrong password")
        .button(AlertButton::new("Try again", form.set(B)).default_action());
    let host =
        &mut Host::new(lines(vec![form.field(A), form.field(B)]).alert(shown.clone(), alert));
    host.click_line(0);
    shown.set(true);
    host.rest();
    assert_eq!(form.focus.get(), None);
    host.press(KeyCode::Enter);
    host.rest();
    host.pipeline
        .advance_animations(std::time::Duration::from_secs(2));
    host.rest();
    assert!(!shown.get());
    form.check(host, Some(B));
}

#[test]
fn none_gives_the_focus_to_what_is_around_the_field() {
    // Around the marked view.
    let (form, around) = (Form::new(), state(false));
    let host = &mut Host::new(
        lines(vec![form.field(A), line(TextField::new(form.b.clone()))]).focusable(around.clone()),
    );
    host.click_line(0);
    assert!(!around.get());
    form.focus.set(None);
    host.rest();
    assert!(around.get());
    form.check(host, None);

    // A control that has no mark does not concern the value.
    host.click_line(1);
    form.focus.set(A);
    form.focus.set(None);
    host.rest();
    host.write('u');
    assert_eq!(form.b.get(), "u");
}

#[test]
fn giving_up_a_panel_leaves_the_panel() {
    let (outer, inner, panel) = (state(false), state(false), state(false));
    let field = line(TextField::new(state(String::new())));
    let host = &mut Host::new(
        lines(vec![field])
            .focusable(inner.clone())
            .focused(panel.clone())
            .focusable(outer.clone()),
    );
    host.click_line(0);
    assert!(panel.get() && host.edits());
    panel.set(false);
    host.rest();
    assert!(!host.edits() && !inner.get() && !panel.get());
    assert!(outer.get());
}

#[test]
fn the_same_request_works_again_and_again() {
    for frames in [false, true] {
        let form = Form::new();
        let host = &mut Host::new(lines(vec![form.field(A), line(Rectangle::new())]));
        let pause = |host: &mut Host| {
            if frames {
                host.rest();
            }
        };
        for _ in 0..3 {
            form.focus.set(A);
            pause(host);
            form.check(host, Some(A));
            host.click(250.0, 350.0);
            assert_eq!(form.focus.get(), None);
            pause(host);
            form.focus.set(A);
            pause(host);
            form.focus.set(None);
            pause(host);
            form.focus.set(A);
            host.rest();
            form.check(host, Some(A));
            host.click(250.0, 350.0);
            form.focus.set(A);
            host.click(250.0, 350.0);
            form.focus.set(A);
            host.rest();
            form.check(host, Some(A));
        }
    }
}

#[test]
fn what_is_set_last_in_a_handler_counts() {
    let form = Form::new();
    let (first, second) = (form.set(B), form.set(A));
    let back = Button::new("Back").on_click(move || {
        first();
        second();
    });
    let (first, second) = (form.set(A), form.set(B));
    let on = Button::new("On").on_click(move || {
        first();
        second();
        first();
        second();
    });
    let host = &mut Host::new(lines(vec![
        form.field(A),
        form.field(B),
        line(back),
        line(on),
    ]));
    for (button, field) in [(2, A), (3, B), (2, A)] {
        host.click(100.0, LINE * (button as f32 + 0.5));
        form.check(host, Some(field));
    }
}

#[test]
fn a_replaced_field_keeps_the_focus() {
    let (form, key) = (Form::new(), state(1_u32));
    let content = form.clone();
    let view = live(&key, move |key| {
        lines(vec![line(content.field(A).key(key)), content.field(B)])
    });
    let host = &mut Host::new(view);
    host.click_line(0);
    key.set(2);
    host.rest();
    form.check(host, Some(A));
}

#[test]
fn without_keys_the_focus_follows_the_field() {
    for fields in [[A, B, C], [B, C, A]] {
        let form = Form::new();
        let order = state([A, B, C]);
        let content = form.clone();
        let host = &mut Host::new(live(&order, move |order| {
            lines(order.iter().map(|field| content.field(*field)).collect())
        }));
        host.click_line(0);
        order.set(fields);
        host.rest();
        form.check(host, Some(A));
    }
}

#[test]
fn initial_focus_acts_once_for_each_time_the_view_appears() {
    let (form, shown) = (Form::new(), state(1));
    let content = form.clone();
    let host = &mut Host::new(live(&shown, move |shown| {
        let mut all = vec![content.field(B)];
        if shown > 0 {
            all.push(line(content.field(A).initial_focus()));
        }
        lines(all)
    }));
    form.check(host, Some(A));
    host.click_line(0);
    form.check(host, Some(B));
    shown.set(2);
    host.rest();
    form.check(host, Some(B));
    shown.set(0);
    host.rest();
    shown.set(1);
    host.rest();
    form.check(host, Some(A));

    // The last of several gets it.
    let host = &mut Host::new(lines(vec![
        line(form.field(A).initial_focus()),
        line(form.field(B).initial_focus()),
    ]));
    form.check(host, Some(B));
}

#[test]
fn starting_at_a_field_focuses_it_when_it_appears() {
    let mut form = Form::new();
    form.focus = FocusState::starting_at(B);
    let host = &mut Host::new(lines(vec![form.field(A), form.field(B)]));
    form.check(host, Some(B));
}

#[test]
fn a_panel_reports_the_focus_inside_it() {
    let (form, panel) = (Form::new(), state(false));
    let host = &mut Host::new(lines(vec![
        AnyView::new(lines(vec![form.field(A), form.field(B)]).focused(panel.clone())),
        form.field(C),
    ]));
    host.click_line(1);
    assert!(panel.get());
    host.click_line(0);
    form.check(host, Some(A));
    assert!(panel.get());
    host.click_line(2);
    assert!(!panel.get());
    // The first control that Tab reaches, and not a text that can be selected.
    panel.set(true);
    host.rest();
    form.check(host, Some(A));
    // Asked for what has the focus inside already.
    host.click_line(1);
    panel.set(false);
    panel.set(true);
    host.rest();
    form.check(host, Some(B));
}

#[test]
fn of_nested_views_with_one_value_the_inner_one_counts() {
    let form = Form::new();
    let host = &mut Host::new(lines(vec![
        AnyView::new(
            lines(vec![form.field(A), line(TextField::new(form.b.clone()))])
                .focused(form.focus.on(Panel)),
        ),
        form.field(C),
    ]));
    host.click_line(0);
    assert_eq!(form.focus.get(), Some(A));
    host.click_line(1);
    assert_eq!(form.focus.get(), Some(Panel));
    host.write('u');
    assert_eq!(form.b.get(), "u");
    host.click_line(0);
    assert_eq!(form.focus.get(), Some(A));
    host.click_line(2);
    assert_eq!(form.focus.get(), Some(C));
    form.focus.set(Panel);
    host.rest();
    // The first control in the panel says that it has the focus.
    form.check(host, Some(A));
}

#[test]
fn a_selectable_text_is_not_the_first_control() {
    let (text, panel) = (state(String::new()), state(false));
    let host = &mut Host::new(
        lines(vec![
            line(Text::new("Read me").text_selection(true)),
            line(TextField::new(text.clone())),
        ])
        .focused(panel.clone()),
    );
    panel.set(true);
    host.rest();
    host.write('x');
    assert_eq!(text.get(), "x");
}

#[test]
fn a_tapped_label_can_keep_the_focus_in_the_field() {
    let form = Form::new();
    let label = |field| {
        line(
            Text::new("Label")
                .frame(200.0, LINE)
                .on_click(form.set(field)),
        )
    };
    let view = lines(vec![form.field(A), form.field(B), label(A), label(B)]);
    let host = &mut Host::new(view);
    for (line, field) in [(2, A), (3, B), (2, A)] {
        for mouse in [false, true] {
            host.click_line(0);
            let y = LINE * (line as f32 + 0.5);
            if mouse {
                host.click(100.0, y);
            } else {
                host.tap(100.0, y);
                assert!(host.edits(), "a browser opens its keyboard only here");
            }
            form.check(host, Some(field));
        }
    }
}

#[test]
fn a_touch_takes_nothing_away_for_a_field_that_is_not_there_yet() {
    let (form, shown) = (Form::new(), state(false));
    let content = form.clone();
    let (ask, show) = (form.set(B), shown.clone());
    let host = &mut Host::new(live(&shown, move |shown| {
        let (ask, show) = (ask.clone(), show.clone());
        let mut all = vec![
            content.field(A),
            // It keeps the focus where it is.
            line(Rectangle::new().on_click(move || {
                show.set(true);
                ask();
            })),
        ];
        if shown {
            all.push(content.field(B));
        }
        lines(all)
    }));
    host.click_line(0);
    host.tap(100.0, LINE * 1.5);
    assert_eq!(form.focus.get(), Some(B));
    host.rest();
    form.check(host, Some(B));
}

#[test]
fn two_views_with_one_value_come_to_rest() {
    let form = Form::new();
    let twin = line(TextField::new(form.b.clone()).focused(form.focus.on(A)));
    let host = &mut Host::new(lines(vec![form.field(A), twin, form.field(C)]));
    form.focus.set(A);
    host.rest();
    host.write('u');
    assert_eq!(form.b.get(), "u", "the last one gets it");
    host.click_line(0);
    host.write('v');
    assert_eq!((form.a.get(), form.focus.get()), ("v".into(), Some(A)));
    host.click_line(1);
    assert_eq!(form.focus.get(), Some(A));
    host.click_line(2);
    form.check(host, Some(C));
}

#[test]
fn of_two_requests_the_last_view_wins_and_the_other_reads_false() {
    let (a, b) = (state(false), state(false));
    let (text_a, text_b) = (state(String::new()), state(String::new()));
    let host = &mut Host::new(lines(vec![
        line(TextField::new(text_a.clone()).focused(a.clone())),
        line(TextField::new(text_b.clone()).focused(b.clone())),
    ]));
    b.set(true);
    a.set(true);
    host.rest();
    assert_eq!((a.get(), b.get()), (false, true));
    // The focus is there already, so only the other one asks for something.
    a.set(true);
    host.rest();
    assert_eq!((a.get(), b.get()), (true, false));
    host.write('x');
    assert_eq!((text_a.get(), text_b.get()), ("x".into(), String::new()));
}

#[test]
fn pages_and_tabs_take_their_focus_along() {
    let (form, page) = (Form::new(), state(0));
    let tab = |form: &Form, field| {
        let form = form.clone();
        move || VStack::new((form.field(field), Rectangle::new()))
    };
    let host = &mut Host::new(TabView::with_selected_index(
        vec![
            TabItem::new("One", tab(&form, A)),
            TabItem::new("Two", tab(&form, B)),
        ],
        page.clone(),
    ));
    form.focus.set(A);
    host.rest();
    form.check(host, Some(A));
    page.set(1);
    host.rest();
    form.check(host, None);
    // The field and its page in one handler.
    page.set(0);
    form.focus.set(A);
    host.rest();
    form.check(host, Some(A));
    form.focus.set(B);
    page.set(1);
    host.rest();
    form.check(host, Some(B));

    use scarlet_ui_core::views::{NavigationLink, NavigationView};
    let links = [("One", A), ("Two", B)];
    let pages = NavigationView::new(
        links.map(|(name, field)| NavigationLink::new(name, tab(&form, field))),
    );
    let page = pages.selected_index_state().clone();
    let host = &mut Host::new(pages);
    form.focus.set(A);
    host.rest();
    form.check(host, Some(A));
    form.focus.set(B);
    page.set(1);
    host.rest();
    form.check(host, Some(B));
    page.set(0);
    host.rest();
    form.check(host, None);
}

#[test]
fn a_row_of_a_long_list_waits_until_it_is_there() {
    let focus = FocusState::new();
    let texts: Rc<Vec<State<String>>> = Rc::new((0..200).map(|_| state(String::new())).collect());
    let (rows, on) = (texts.clone(), focus.clone());
    let list = LazyVStack::new(200, LINE, move |index| {
        TextField::new(rows[index].clone())
            .focused(on.on(Row(index)))
            .frame(200.0, LINE)
    });
    let host = &mut Host::new(ScrollView::new(list).vertical());
    host.click_line(1);
    assert_eq!(focus.get(), Some(Row(1)));
    // Out of view, the row is dropped at some point.
    host.scroll(6000.0);
    host.rest();
    assert_eq!(focus.get(), None);
    assert!(!host.edits());
    focus.set(Row(2));
    host.rest();
    assert_eq!(focus.get(), Some(Row(2)));
    assert!(!host.edits());
    host.scroll(-6000.0);
    host.rest();
    assert_eq!(focus.get(), Some(Row(2)));
    host.write('x');
    assert_eq!(texts[2].get(), "x");
}

#[test]
fn a_list_reports_the_focus_that_it_takes_itself() {
    let (items, selected, focused) = (state(vec![1, 2, 3]), state(None), state(false));
    let form = Form::new();
    let list = ListView::new(items, selected.clone(), LINE, |_, item: i32, _| {
        Text::new(format!("{item}"))
    })
    .keyboard_selection(true);
    let host = &mut Host::new(lines(vec![
        AnyView::new(list.focused(focused.clone()).frame(200.0, 3.0 * LINE)),
        form.field(A),
    ]));
    focused.set(true);
    host.rest();
    host.press(KeyCode::Down);
    host.rest();
    assert_eq!(selected.get(), Some(0));
    host.click(100.0, 3.5 * LINE);
    host.rest();
    assert!(!focused.get());
    form.check(host, Some(A));
}

#[test]
fn a_value_control_is_focused_like_any_other() {
    let (value, focused) = (state(0.5), state(false));
    let enabled = state(true);
    let (shown, on) = (value.clone(), focused.clone());
    let host = &mut Host::new(live(&enabled, move |enabled| {
        ValueControl::new(shown.clone(), 0.0..=1.0)
            .step(0.25)
            .content(|_| Rectangle::new().frame(100.0, LINE))
            .focused(on.clone())
            .disabled(!enabled)
    }));
    focused.set(true);
    host.rest();
    host.press(KeyCode::Up);
    assert_eq!(value.get(), 0.75);
    enabled.set(false);
    host.rest();
    assert!(!focused.get());
}

#[test]
fn a_view_that_takes_keys_itself_can_be_marked() {
    let (own, focused) = (state(false), state(false));
    let keys = Rc::new(Cell::new(0));
    let count = keys.clone();
    let host = &mut Host::new(lines(vec![
        line(
            Rectangle::new()
                .on_key(move |_| {
                    count.set(count.get() + 1);
                    true
                })
                .focusable(own.clone())
                .focused(focused.clone()),
        ),
        line(TextField::new(state(String::new()))),
    ]));
    focused.set(true);
    host.rest();
    assert!(own.get());
    own.set(false);
    host.rest();
    assert!(!focused.get());
    own.set(true);
    host.rest();
    assert!(focused.get());
}

#[test]
fn two_windows_have_a_focus_each() {
    let (one, two) = (Form::new(), Form::new());
    let window = |form: &Form| Host::new(lines(vec![form.field(A), form.field(B)]));
    let (first, second) = (&mut window(&one), &mut window(&two));
    first.click_line(0);
    second.click_line(1);
    one.check(first, Some(A));
    two.check(second, Some(B));
    one.focus.set(B);
    second.rest();
    two.check(second, Some(B));
    first.rest();
    one.check(first, Some(B));
    two.check(second, Some(B));
    // A window that is no longer active keeps the value and the focus.
    first.send(Event::Focus(FocusEvent::Lost));
    first.rest();
    first.send(Event::Focus(FocusEvent::Gained));
    one.check(first, Some(B));
}

#[test]
fn a_software_keyboard_that_a_person_closes_takes_the_focus() {
    let form = Form::new();
    let host = &mut Host::new(lines(vec![form.field(A)]));
    form.focus.set(A);
    host.rest();
    host.send(Event::TextInputDismissed {
        context_id: 1,
        serial: 1,
    });
    form.check(host, None);
}

#[test]
fn return_goes_on_and_a_button_sends_the_focus_to_what_is_missing() {
    let form = Form::new();
    let (next, check) = (form.set(B), form.clone());
    let log = Rc::new(RefCell::new(Vec::new()));
    let sent = log.clone();
    let sign_in = move || {
        let missing = [A, B]
            .into_iter()
            .find(|field| check.text(*field).get().is_empty());
        match missing {
            Some(field) => check.focus.set(field),
            None => sent.borrow_mut().push(check.text(A).get()),
        }
    };
    let submit = sign_in.clone();
    let host = &mut Host::new(lines(vec![
        line(
            TextField::new(form.a.clone())
                .on_submit(next)
                .focused(form.focus.on(A))
                .initial_focus(),
        ),
        line(
            TextField::new(form.b.clone())
                .on_submit(submit)
                .focused(form.focus.on(B)),
        ),
        line(Button::new("Sign In").on_click(sign_in)),
    ]));
    let press = |host: &mut Host| {
        host.click(100.0, 2.5 * LINE);
        host.rest();
    };
    press(host);
    assert_eq!(form.focus.get(), Some(A));
    host.write('n');
    host.press(KeyCode::Enter);
    host.write('p');
    host.rest();
    assert_eq!((form.a.get(), form.b.get()), ("n".into(), "p".into()));
    host.press(KeyCode::Backspace);
    host.press(KeyCode::Enter);
    host.rest();
    assert_eq!(form.focus.get(), Some(B), "it stays where it is");
    press(host);
    assert_eq!(form.focus.get(), Some(B));
    host.write('p');
    press(host);
    assert_eq!(*log.borrow(), ["n"]);
    assert_eq!(form.focus.get(), None, "the button has it");
}

#[test]
fn a_change_of_the_focus_describes_no_component_again() {
    let described = Rc::new(Cell::new(0));
    let (form, nothing) = (FocusState::new(), state(()));
    let rows = (0..200).map(|index| {
        let count = described.clone();
        line(
            live(&nothing, move |()| {
                count.set(count.get() + 1);
                TextField::new(state(String::new()))
            })
            .focused(form.on(Row(index))),
        )
    });
    let host = &mut Host::new(ScrollView::new(lines(rows.collect())).vertical());
    let before = described.get();
    for index in [3, 150, 0, 199] {
        form.set(Row(index));
        host.rest();
        assert!(host.edits());
        assert_eq!(form.get(), Some(Row(index)));
    }
    assert_eq!(described.get(), before);
}

#[test]
fn tab_shows_the_field_that_it_moves_to() {
    // The application's own moves need the window, see the tests of the runner.
    let form = Form::new();
    let gap = || AnyView::new(Rectangle::new().frame(100.0, 900.0));
    let host = &mut Host::new(
        ScrollView::new(lines(vec![form.field(A), gap(), form.field(B)])).vertical(),
    );
    host.click_line(0);
    host.press(KeyCode::Tab);
    host.rest();
    assert_eq!(form.focus.get(), Some(B));
    let caret = host.caret();
    assert!(caret.top() >= 0.0 && caret.bottom() <= HEIGHT, "{caret:?}");
}

#[test]
fn the_first_control_of_a_list_is_that_of_tab() {
    let list = state(false);
    let texts: Vec<_> = (0..3).map(|_| state(String::new())).collect();
    let (rows, header) = (texts.clone(), texts[2].clone());
    // Only the second row has a header, which has a field too.
    let content = LazyVStack::fitting(2, LINE, move |index| {
        line(TextField::new(rows[index].clone()))
    })
    .section_headers([1], LINE, move |_| line(TextField::new(header.clone())));
    let host = &mut Host::new(
        ScrollView::new(content)
            .sticky_headers(true)
            .vertical()
            .frame(200.0, 300.0)
            .focused(list.clone()),
    );
    list.set(true);
    host.rest();
    host.write('x');
    let typed = texts.iter().position(|text| !text.get().is_empty());
    assert_eq!(typed, Some(0));
    host.press(KeyCode::Tab);
    host.write('x');
    assert_eq!(texts[2].get(), "x", "the header comes second");
}

#[test]
fn a_held_return_goes_on_by_one_field() {
    let form = Form::new();
    let submitted = Rc::new(Cell::new(0));
    let count = submitted.clone();
    let host = &mut Host::new(lines(vec![
        line(
            TextField::new(form.a.clone())
                .on_submit(form.set(B))
                .focused(form.focus.on(A)),
        ),
        line(
            TextField::new(form.b.clone())
                .on_submit(move || count.set(count.get() + 1))
                .focused(form.focus.on(B)),
        ),
    ]));
    let (keycode, modifiers) = (KeyCode::Enter, KeyModifiers::empty());
    for frames in [false, true] {
        host.click_line(0);
        for _ in 0..4 {
            host.send(Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
            if frames {
                host.rest();
            }
        }
        host.send(Event::Keyboard(KeyEvent::Released { keycode, modifiers }));
        host.rest();
        assert_eq!((form.focus.get(), submitted.replace(0)), (Some(B), 0));
        host.press(KeyCode::Enter);
        assert_eq!(submitted.replace(0), 1);
    }
}

#[test]
fn text_that_is_being_composed_stays_out_of_the_next_field() {
    let form = Form::new();
    let host = &mut Host::new(lines(vec![form.field(A), form.field(B)]));
    host.click_line(0);
    host.write('a');
    let compose = |host: &mut Host| {
        host.send(Event::TextInputPreedit {
            context_id: 1,
            serial: 1,
            cursor_byte: 1,
            anchor_byte: 0,
            text: "k".into(),
            spans: Vec::new(),
        });
    };
    compose(host);
    form.focus.set(B);
    host.rest();
    assert_eq!((form.a.get().as_str(), form.b.get().as_str()), ("a", ""));
    form.focus.set(A);
    host.rest();
    host.write('b');
    assert_eq!(form.a.get(), "ab", "nothing is left of the composition");
}

#[test]
fn a_field_in_nested_scroll_views_is_shown() {
    let focus = FocusState::new();
    let column = |column: usize| {
        let rows = (0..20).map(|row| {
            line(TextField::new(state(String::new())).focused(focus.on(Row(column * 100 + row))))
        });
        ScrollView::new(lines(rows.collect()))
            .vertical()
            .frame(200.0, 150.0)
    };
    let columns = HStack::new((0..5).map(column).collect::<Vec<_>>()).spacing(0.0);
    let host = &mut Host::new(
        ScrollView::new(VStack::new((
            Rectangle::new().frame(10.0, 700.0),
            ScrollView::new(columns).horizontal().frame(250.0, 150.0),
            Rectangle::new().frame(10.0, 700.0),
        )))
        .vertical(),
    );
    for field in [Row(419), Row(0), Row(310), Row(300)] {
        focus.set(field);
        host.rest();
        // By hand, as without the runner nothing asks after the frame.
        host.send(Event::Mouse(MouseEvent::Moved { x: 1.0, y: 1.0 }));
        host.rest();
        let caret = host.caret();
        assert!(
            caret.top() >= 0.0
                && caret.bottom() <= HEIGHT
                && caret.left() >= 0.0
                && caret.right() <= 250.0,
            "{field:?}: {caret:?}"
        );
    }
}

/// What an application or a person does, in any order, leaves the value and the
/// focus in agreement.
#[test]
fn any_order_of_changes_comes_to_rest_with_the_right_value() {
    #[derive(Clone, PartialEq)]
    struct Shape {
        order: Vec<(Field, bool)>,
        plain: bool,
    }
    let mut seed = 1_u32;
    let mut random = move |below: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed % below
    };
    for round in 0..6 {
        let form = Form::new();
        let other = state(String::new());
        let sheet = state(false);
        let shape = state(Shape {
            order: vec![(A, true), (B, true), (C, true)],
            plain: true,
        });
        let (content, plain) = (form.clone(), other.clone());
        let host = &mut Host::new(
            live(&shape, move |shape| {
                let mut all: Vec<_> = (shape.order.iter())
                    .map(|(field, enabled)| AnyView::new(content.field(*field).disabled(!*enabled)))
                    .collect();
                if shape.plain {
                    all.push(line(TextField::new(plain.clone())));
                }
                lines(all)
            })
            .sheet(sheet.clone(), || Text::new("Sheet").frame(100.0, 50.0)),
        );
        let mut log = Vec::new();
        for _ in 0..60 {
            let what = random(9);
            log.push(what);
            match what {
                0 => host.click(100.0, LINE * (random(5) as f32 + 0.5)),
                1 => host.tap(100.0, LINE * (random(5) as f32 + 0.5)),
                2 => host.press(KeyCode::Tab),
                3 | 4 => {
                    let field = [Some(A), Some(B), Some(C), None][random(4) as usize];
                    form.focus.set(field);
                }
                5 => shape.update(|shape| {
                    if !shape.order.is_empty() {
                        let index = random(shape.order.len() as u32) as usize;
                        shape.order[index].1 ^= true;
                    }
                }),
                6 => shape.update(|shape| {
                    let field = [A, B, C][random(3) as usize];
                    match shape.order.iter().position(|(it, _)| *it == field) {
                        Some(index) => drop(shape.order.remove(index)),
                        None => {
                            let index = random(shape.order.len() as u32 + 1) as usize;
                            shape.order.insert(index, (field, true));
                        }
                    }
                }),
                7 => shape.update(|shape| shape.plain ^= true),
                _ => sheet.set(!sheet.get()),
            }
            if random(3) == 0 {
                continue;
            }
            host.rest();
            host.pipeline
                .advance_animations(std::time::Duration::from_secs(2));
            host.rest();
            let value = form.focus.get();
            let there =
                value.filter(|field| !sheet.get() && shape.get().order.contains(&(*field, true)));
            for text in [&form.a, &form.b, &form.c, &other] {
                text.set(String::new());
            }
            host.write('x');
            let typed = [A, B, C]
                .into_iter()
                .find(|field| !form.text(*field).get().is_empty());
            assert_eq!(typed, there, "round {round}: {value:?} after {log:?}");
        }
    }
}
