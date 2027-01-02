//! Keyboard focus integration tests through the mounted rendering pipeline.
use super::*;
use crate::event::{KeyCode, KeyEvent, KeyModifiers};
use crate::geometry::Size;
use crate::pipeline::RenderingPipeline;
use crate::state::State;
use crate::view::{View, ViewExt};
use crate::views::{
    Button, HStack, ScrollView, Select, Slider, Spacer, TabItem, TabView, TextField, TextSelection,
    TextView, Toggle, VStack, Window,
};
use alloc::{boxed::Box, rc::Rc, string::String, vec};
use core::cell::Cell;

fn state<T: Clone + Send + Sync + 'static>(value: T) -> State<T> {
    State::new(value)
}

fn pipeline(view: impl View + Clone + 'static) -> RenderingPipeline {
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_root(
        Window::new("Keyboard focus", view)
            .decorated(false)
            .size(Size::new(500.0, 400.0))
            .create_element(),
    );
    pipeline.layout_initial();
    pipeline
}

fn tab(pipeline: &mut RenderingPipeline, reverse: bool) -> bool {
    pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed {
        keycode: KeyCode::Tab,
        modifiers: KeyModifiers {
            shift: reverse,
            ..KeyModifiers::empty()
        },
    }))
}

fn focused(pipeline: &RenderingPipeline) -> Option<ElementId> {
    pipeline
        .element_tree()
        .find_keyboard_focus_path_ids()
        .and_then(|path| path.last().copied())
}

fn focused_count(element: &dyn Element) -> usize {
    usize::from(element.wants_keyboard_focus())
        + element
            .children()
            .iter()
            .map(|child| focused_count(child.as_ref()))
            .sum::<usize>()
}

#[test]
fn automatic_keyboard_policy_follows_focus_without_disabling_ime() {
    let normal = state(String::new());
    let suppressed = state(String::new());
    let mut pipeline = pipeline(VStack::new((
        TextField::new(normal.clone()).frame(200.0, 32.0),
        TextField::new(suppressed.clone())
            .automatic_software_keyboard(false)
            .frame(200.0, 32.0),
        Button::new("Done"),
    )));
    for _ in 0..2 {
        assert!(tab(&mut pipeline, false));
        assert!(
            pipeline
                .focused_text_input_state()
                .unwrap()
                .automatic_software_keyboard
        );
        assert!(pipeline.handle_event(&Event::Keyboard(KeyEvent::Char { c: 'a' })));
        assert!(tab(&mut pipeline, false));
        assert!(
            !pipeline
                .focused_text_input_state()
                .unwrap()
                .automatic_software_keyboard
        );
        assert!(pipeline.handle_event(&Event::TextInputCommit {
            context_id: 1,
            serial: 1,
            text: "語".into(),
        }));
        assert!(pipeline.handle_event(&Event::Keyboard(KeyEvent::Char { c: 'b' })));
        assert!(tab(&mut pipeline, false));
        assert!(pipeline.focused_text_input_state().is_none());
    }
    assert_eq!(normal.get(), "aa");
    assert_eq!(suppressed.get(), "語b語b");
}

#[derive(Clone)]
struct AutomaticKeyboardEditor {
    text: State<String>,
    selection: State<TextSelection>,
    automatic: State<bool>,
    multiline: bool,
}

impl View for AutomaticKeyboardEditor {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(crate::element::ComponentElement::new_with_builder(
            self.clone(),
            |view| {
                if view.multiline {
                    Box::new(
                        TextView::new(view.text.clone(), view.selection.clone())
                            .automatic_software_keyboard(view.automatic.get())
                            .autofocus(true)
                            .frame(200.0, 64.0),
                    )
                } else {
                    Box::new(
                        TextField::new(view.text.clone())
                            .automatic_software_keyboard(view.automatic.get())
                            .autofocus(true)
                            .frame(200.0, 32.0),
                    )
                }
            },
        ))
    }
    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        vec![&self.automatic]
    }
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

#[test]
fn automatic_keyboard_toggle_preserves_focus_selection_and_active_composition() {
    for multiline in [false, true] {
        let editor = AutomaticKeyboardEditor {
            text: state(String::from("ab")),
            selection: state(TextSelection::collapsed(2)),
            automatic: state(true),
            multiline,
        };
        let mut pipeline = pipeline(editor.clone());
        pipeline.render_for_present().unwrap();
        let id = focused(&pipeline);
        // Select the final character using an external keyboard.
        assert!(pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed {
            keycode: KeyCode::Left,
            modifiers: KeyModifiers {
                shift: true,
                ..KeyModifiers::empty()
            },
        })));
        let selection = pipeline.focused_text_input_state().unwrap();
        assert_ne!(selection.cursor_byte, selection.anchor_byte);
        assert!(selection.automatic_software_keyboard);
        assert!(pipeline.handle_event(&Event::TextInputPreedit {
            context_id: 1,
            serial: 1,
            cursor_byte: 3,
            anchor_byte: 3,
            text: "語".into(),
            spans: vec![],
        }));
        let composing_caret = pipeline.focused_text_input_state().unwrap().cursor_rect;
        for automatic in [false, true, false] {
            editor.automatic.set(automatic);
            pipeline.render_for_present().unwrap();
            let input = pipeline
                .focused_text_input_state()
                .expect("IME remains enabled");
            assert_eq!(focused(&pipeline), id);
            assert_eq!(input.automatic_software_keyboard, automatic);
            assert_eq!(input.surrounding_text, "ab");
            assert_eq!(
                (input.cursor_byte, input.anchor_byte),
                (selection.cursor_byte, selection.anchor_byte)
            );
            assert_eq!(
                input.cursor_rect, composing_caret,
                "preedit survives policy rebuild"
            );
        }
        assert!(pipeline.handle_event(&Event::TextInputCommit {
            context_id: 1,
            serial: 2,
            text: "語".into(),
        }));
        assert_eq!(editor.text.get(), "a語");
        assert!(
            pipeline.handle_event(&Event::TextInputDeleteSurroundingText {
                context_id: 1,
                serial: 3,
                before_bytes: 3,
                after_bytes: 0,
            })
        );
        assert_eq!(editor.text.get(), "a");
        assert!(pipeline.handle_event(&Event::Keyboard(KeyEvent::Char { c: 'z' })));
        assert_eq!(editor.text.get(), "az");
    }
}

#[test]
fn text_view_defaults_to_automatic_keyboard_for_both_document_bindings() {
    use crate::views::TextDocument;
    let text = String::from("editable");
    for view in [
        TextView::new(
            state(text.clone()),
            state(TextSelection::collapsed(text.len())),
        ),
        TextView::with_document(
            state(TextDocument::from_str(&text)),
            state(TextSelection::collapsed(text.len())),
        ),
    ] {
        let pipeline = pipeline(view.autofocus(true));
        assert!(
            pipeline
                .focused_text_input_state()
                .unwrap()
                .automatic_software_keyboard
        );
    }
}

#[test]
fn tab_and_shift_tab_visit_nested_enabled_controls_once_and_wrap() {
    let calls = Rc::new(Cell::new(0));
    let count = calls.clone();
    let view = VStack::new((
        TextField::new(state(String::from("text"))).frame(200.0, 32.0),
        HStack::new((
            Toggle::new(state(false)),
            Slider::new(state(0.5)).frame(150.0, 32.0),
        ))
        .spacing(10.0),
        Select::new(vec![String::from("disabled")], state(0)).enabled(false),
        Select::new(vec![String::from("one"), String::from("two")], state(0)),
        Button::new("Done").on_click(move || count.set(count.get() + 1)),
    ))
    .spacing(10.0);
    let mut pipeline = pipeline(view);
    let order = pipeline.element_tree().keyboard_focus_candidates();
    assert_eq!(order.len(), 5);
    for expected in order.iter().copied().chain(core::iter::once(order[0])) {
        assert!(tab(&mut pipeline, false));
        assert_eq!(focused(&pipeline), Some(expected));
        assert_eq!(focused_count(pipeline.element_tree().root().unwrap()), 1);
    }
    assert!(tab(&mut pipeline, true));
    assert_eq!(focused(&pipeline), order.last().copied());
    for key in [
        KeyEvent::Pressed {
            keycode: KeyCode::Enter,
            modifiers: KeyModifiers::empty(),
        },
        KeyEvent::Released {
            keycode: KeyCode::Enter,
            modifiers: KeyModifiers::empty(),
        },
    ] {
        assert!(pipeline.handle_event(&Event::Keyboard(key)));
    }
    assert_eq!(calls.get(), 1);
    for expected in order.iter().rev().skip(1) {
        assert!(tab(&mut pipeline, true));
        assert_eq!(focused(&pipeline), Some(*expected));
    }
}

#[test]
fn reverse_tab_without_focus_starts_at_the_last_target() {
    let mut pipeline = pipeline(HStack::new((
        Toggle::new(state(false)),
        Toggle::new(state(false)),
    )));
    let order = pipeline.element_tree().keyboard_focus_candidates();
    assert_eq!(order.len(), 2);
    assert!(tab(&mut pipeline, true));
    assert_eq!(focused(&pipeline), order.last().copied());
}

#[test]
fn traversal_reaches_scrolled_controls_and_skips_those_never_visible() {
    let scroll = ScrollView::new(VStack::new((
        TextField::new(state(String::from("visible"))).frame(180.0, 32.0),
        Spacer::new().frame_height(120.0),
        TextField::new(state(String::from("offscreen"))).frame(180.0, 32.0),
    )))
    .frame(200.0, 50.0);
    let mut pipeline = pipeline(VStack::new((
        Toggle::new(state(false)).frame(50.0, 0.0),
        scroll,
        Toggle::new(state(false)).enabled(false),
        Select::new(vec![], state(0)),
    )));
    let order = pipeline.element_tree().keyboard_focus_candidates();
    assert_eq!(order.len(), 2);
    for stop in [0, 1, 0] {
        assert!(tab(&mut pipeline, false));
        assert_eq!(focused(&pipeline), Some(order[stop]));
        // It stays the same whatever is scrolled into view.
        assert_eq!(pipeline.element_tree().keyboard_focus_candidates(), order);
    }
}

#[test]
fn tab_only_visits_the_active_tab_and_recovers_after_its_replacement() {
    let selected = state(0);
    let view = TabView::with_selected_index(
        vec![
            TabItem::new("First", || TextField::new(state(String::from("first")))),
            TabItem::new("Second", || Toggle::new(state(false))),
        ],
        selected.clone(),
    );
    let mut pipeline = pipeline(view);
    assert_eq!(pipeline.element_tree().keyboard_focus_candidates().len(), 1);
    assert!(tab(&mut pipeline, false));
    let first = focused(&pipeline);
    selected.set(1);
    pipeline.render_for_present().unwrap();
    let order = pipeline.element_tree().keyboard_focus_candidates();
    assert_eq!(order.len(), 1);
    assert_ne!(Some(order[0]), first);
    assert!(tab(&mut pipeline, false));
    assert_eq!(focused(&pipeline), Some(order[0]));
}

#[test]
fn moving_focus_closes_select_popup_and_preserves_single_line_text() {
    let text = state(String::from("unchanged"));
    let select = Select::new(vec![String::from("one"), String::from("two")], state(0));
    let expanded = select.expanded().clone();
    let mut pipeline = pipeline(
        VStack::new((
            TextField::new(text.clone()),
            select,
            Toggle::new(state(false)),
        ))
        .spacing(8.0),
    );
    let order = pipeline.element_tree().keyboard_focus_candidates();
    tab(&mut pipeline, false);
    tab(&mut pipeline, false);
    assert_eq!(text.get(), "unchanged");
    pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed {
        keycode: KeyCode::Enter,
        modifiers: KeyModifiers::empty(),
    }));
    assert!(expanded.get());
    assert!(tab(&mut pipeline, false));
    assert!(!expanded.get());
    assert_eq!(focused(&pipeline), Some(order[2]));
}

#[test]
fn multiline_editor_keeps_tab_for_indentation() {
    let text = state(String::from("abc"));
    let mut pipeline = pipeline(VStack::new((
        TextView::new(text.clone(), state(TextSelection::default())).frame(250.0, 100.0),
        Toggle::new(state(false)),
    )));
    assert!(tab(&mut pipeline, false));
    let editor = focused(&pipeline);
    assert!(tab(&mut pipeline, false));
    assert_eq!(focused(&pipeline), editor);
    assert_eq!(text.get(), "\tabc");
}

#[test]
fn modified_tab_is_not_hijacked_for_focus_navigation() {
    let mut pipeline = pipeline(HStack::new((
        Toggle::new(state(false)),
        Toggle::new(state(false)),
    )));
    tab(&mut pipeline, false);
    let first = focused(&pipeline);
    for modifiers in [
        KeyModifiers {
            control: true,
            ..KeyModifiers::empty()
        },
        KeyModifiers {
            alt: true,
            ..KeyModifiers::empty()
        },
        KeyModifiers {
            super_key: true,
            ..KeyModifiers::empty()
        },
    ] {
        pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed {
            keycode: KeyCode::Tab,
            modifiers,
        }));
        assert_eq!(focused(&pipeline), first);
    }
}

#[derive(Clone)]
struct DynamicField {
    text: State<String>,
    request: State<u64>,
    visible: State<bool>,
}

impl View for DynamicField {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(crate::element::ComponentElement::new_with_builder(
            self.clone(),
            |view| {
                if view.visible.get() {
                    Box::new(
                        TextField::new(view.text.clone())
                            .autofocus(view.request.get() != 0)
                            .key(alloc::format!("field-{}", view.request.get()))
                            .frame(200.0, 32.0),
                    )
                } else {
                    Box::new(Spacer::new().frame(200.0, 32.0))
                }
            },
        ))
    }
    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        vec![&self.request, &self.visible]
    }
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

#[test]
fn keyed_autofocus_takes_keyboard_and_ime_from_the_previous_grid_target() {
    let field = DynamicField {
        text: state(String::new()),
        request: state(0),
        visible: state(true),
    };
    let grid_focused = state(true);
    let mut pipeline = pipeline(VStack::new((
        field.clone(),
        Spacer::new()
            .frame(200.0, 60.0)
            .focusable(grid_focused.clone()),
    )));
    pipeline.render_for_present().unwrap();
    let grid_id = focused(&pipeline);
    assert!(grid_focused.get());

    for request in [1, 2] {
        field.request.set(request);
        pipeline.render_for_present().unwrap();
        assert!(!grid_focused.get(), "autofocus must release the old owner");
        assert_ne!(focused(&pipeline), grid_id);
        assert_eq!(focused_count(pipeline.element_tree().root().unwrap()), 1);
        assert!(pipeline.element_tree().focused_text_input_state().is_some());
        assert!(pipeline.handle_event(&Event::Keyboard(KeyEvent::Char { c: 'x' })));
        assert!(pipeline.handle_event(&Event::TextInputCommit {
            context_id: 1,
            serial: request as u32,
            text: "語".into(),
        }));
        pipeline.render_for_present().unwrap();
        assert_eq!(focused_count(pipeline.element_tree().root().unwrap()), 1);

        grid_focused.set(true);
        pipeline.render_for_present().unwrap();
        assert_eq!(focused(&pipeline), grid_id);
        assert!(pipeline.element_tree().focused_text_input_state().is_none());
    }
    assert_eq!(field.text.get(), "x語x語");
}

#[test]
fn removing_the_focused_editor_restores_the_ancestor_shortcut_route() {
    let field = DynamicField {
        text: state(String::new()),
        request: state(1),
        visible: state(true),
    };
    let root_focused = state(true);
    let shortcuts = Rc::new(Cell::new(0));
    let count = shortcuts.clone();
    let mut pipeline = pipeline(
        VStack::new((field.clone(), Button::new("Other")))
            .focusable(root_focused.clone())
            .on_event_capture(move |event| {
                if let Event::Keyboard(KeyEvent::Pressed {
                    keycode: KeyCode::Char('3'),
                    modifiers,
                }) = event
                    && modifiers.control
                {
                    count.set(count.get() + 1);
                    return true;
                }
                false
            }),
    );
    pipeline.render_for_present().unwrap();
    assert!(!root_focused.get(), "the child is the sole initial owner");
    assert!(pipeline.element_tree().focused_text_input_state().is_some());
    field.visible.set(false);
    pipeline.render_for_present().unwrap();
    assert!(root_focused.get());
    assert_eq!(focused_count(pipeline.element_tree().root().unwrap()), 1);
    assert!(pipeline.element_tree().focused_text_input_state().is_none());
    assert!(pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed {
        keycode: KeyCode::Char('3'),
        modifiers: KeyModifiers {
            control: true,
            ..KeyModifiers::empty()
        },
    })));
    assert_eq!(shortcuts.get(), 1);
    assert!(tab(&mut pipeline, false));
    assert!(!root_focused.get(), "Tab moves from the restored ancestor");
}

#[test]
fn existing_field_blur_returns_focus_to_its_ancestor() {
    let parent_focused = state(true);
    let mut pipeline = pipeline(
        TextField::new(state(String::from("text")))
            .autofocus(true)
            .focusable(parent_focused.clone()),
    );
    pipeline.render_for_present().unwrap();
    assert!(!parent_focused.get());
    assert!(pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed {
        keycode: KeyCode::Escape,
        modifiers: KeyModifiers::empty(),
    })));
    pipeline.render_for_present().unwrap();
    assert!(parent_focused.get());
    assert_eq!(focused_count(pipeline.element_tree().root().unwrap()), 1);
    assert!(pipeline.element_tree().focused_text_input_state().is_none());
}

fn press(pipeline: &mut RenderingPipeline, keycode: KeyCode) -> bool {
    pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed {
        keycode,
        modifiers: KeyModifiers::empty(),
    }))
}

fn scroll_offsets(element: &dyn Element, offsets: &mut Vec<Point>) {
    if element
        .render_object()
        .is_some_and(|render| render.owns_child_viewport())
    {
        offsets.push(element.children()[0].bounds().origin);
    }
    for child in element.children() {
        scroll_offsets(child.as_ref(), offsets);
    }
}

fn offsets(pipeline: &RenderingPipeline) -> Vec<Point> {
    let mut offsets = Vec::new();
    scroll_offsets(pipeline.element_tree().root().unwrap(), &mut offsets);
    offsets
}

#[test]
fn page_navigation_reveals_offscreen_form_actions_without_pointer_input() {
    let activated = Rc::new(Cell::new(0));
    let saved = activated.clone();
    let mut pipeline = pipeline(
        ScrollView::new(
            VStack::new((
                Select::new(vec![String::from("Style")], state(0)).frame(180.0, 32.0),
                Spacer::new().frame(180.0, 240.0),
                Button::new("Save again")
                    .on_click(move || saved.set(saved.get() + 1))
                    .frame(180.0, 32.0),
            ))
            .spacing(0.0),
        )
        .content_size(200.0, 304.0)
        .frame(200.0, 80.0),
    );
    pipeline.render_for_present().unwrap();
    assert_eq!(pipeline.element_tree().keyboard_focus_candidates().len(), 2);
    assert!(tab(&mut pipeline, false));
    assert!(press(&mut pipeline, KeyCode::PageDown));
    assert_eq!(offsets(&pipeline)[0].y, -72.0);
    assert!(press(&mut pipeline, KeyCode::PageDown));
    assert!(press(&mut pipeline, KeyCode::PageDown));
    pipeline.render_for_present().unwrap();
    assert!(
        tab(&mut pipeline, false),
        "the action is now inside the viewport"
    );
    assert!(press(&mut pipeline, KeyCode::Enter));
    assert!(pipeline.handle_event(&Event::Keyboard(KeyEvent::Released {
        keycode: KeyCode::Enter,
        modifiers: KeyModifiers::empty(),
    })));
    assert_eq!(activated.get(), 1);
    assert!(press(&mut pipeline, KeyCode::Home));
    assert_eq!(offsets(&pipeline)[0].y, 0.0);
    assert!(press(&mut pipeline, KeyCode::End));
    assert_eq!(offsets(&pipeline)[0].y, -224.0);
    assert!(press(&mut pipeline, KeyCode::PageUp));
    assert_eq!(offsets(&pipeline)[0].y, -152.0);
}

#[test]
fn page_keys_navigate_an_open_select_without_scrolling_its_parent() {
    let selected = state(0);
    let mut pipeline = pipeline(
        ScrollView::new(
            VStack::new((
                Select::new(
                    (0..20).map(|i| alloc::format!("Option {i}")).collect(),
                    selected.clone(),
                )
                .max_visible_rows(4)
                .frame(180.0, 32.0),
                Spacer::new().frame(180.0, 268.0),
            ))
            .spacing(0.0),
        )
        .content_size(200.0, 300.0)
        .frame(200.0, 100.0),
    );
    pipeline.render_for_present().unwrap();
    assert!(tab(&mut pipeline, false));
    assert!(press(&mut pipeline, KeyCode::Enter));
    assert!(pipeline.handle_event(&Event::Keyboard(KeyEvent::Released {
        keycode: KeyCode::Enter,
        modifiers: KeyModifiers::empty(),
    })));
    for key in [KeyCode::PageDown, KeyCode::PageDown, KeyCode::PageUp] {
        assert!(press(&mut pipeline, key));
        assert_eq!(offsets(&pipeline)[0], Point::ZERO);
    }
    assert!(press(&mut pipeline, KeyCode::Enter));
    assert_eq!(selected.get(), 3);
    assert!(
        press(&mut pipeline, KeyCode::PageDown),
        "closed Select lets the form page"
    );
    assert_eq!(offsets(&pipeline)[0].y, -90.0);
}

#[test]
fn paging_nested_scrolls_moves_the_nearest_viewport_then_bubbles_at_its_edge() {
    let inner = ScrollView::new(
        VStack::new((
            Button::new("Focused").frame(160.0, 32.0),
            Spacer::new().frame(160.0, 168.0),
        ))
        .spacing(0.0),
    )
    .content_size(180.0, 200.0)
    .frame(180.0, 80.0);
    let mut pipeline = pipeline(
        ScrollView::new(VStack::new((inner, Spacer::new().frame(200.0, 320.0))).spacing(0.0))
            .content_size(200.0, 400.0)
            .frame(200.0, 100.0),
    );
    pipeline.render_for_present().unwrap();
    assert!(tab(&mut pipeline, false));
    pipeline.render_for_present().unwrap();
    assert!(press(&mut pipeline, KeyCode::End));
    assert_eq!(
        offsets(&pipeline),
        vec![Point::ZERO, Point::new(0.0, -120.0)]
    );
    pipeline.render_for_present().unwrap();
    assert!(pipeline.pipeline_owner().last_paint_ids().is_empty());
    assert_eq!(pipeline.pipeline_owner().last_composite_ids().len(), 1);
    assert!(press(&mut pipeline, KeyCode::End));
    assert_eq!(
        offsets(&pipeline),
        vec![Point::new(0.0, -300.0), Point::new(0.0, -120.0)]
    );
    pipeline.render_for_present().unwrap();
    assert!(pipeline.pipeline_owner().last_paint_ids().is_empty());
    assert_eq!(pipeline.pipeline_owner().last_composite_ids().len(), 1);
    assert!(!press(&mut pipeline, KeyCode::End));
}

#[test]
fn editor_and_slider_navigation_do_not_scroll_the_enclosing_form() {
    let selection = state(TextSelection::default());
    let text = state("line\n".repeat(50));
    let single = state(String::from("single line"));
    let value = state(0.5);
    let mut pipeline = pipeline(
        ScrollView::new(
            VStack::new((
                TextView::new(text.clone(), selection.clone()).frame(180.0, 60.0),
                TextField::new(single.clone()).frame(180.0, 32.0),
                Slider::new(value.clone()).frame(180.0, 32.0),
                Spacer::new().frame(180.0, 300.0),
            ))
            .spacing(0.0),
        )
        .content_size(200.0, 424.0)
        .frame(200.0, 140.0),
    );
    pipeline.render_for_present().unwrap();
    assert!(tab(&mut pipeline, false));
    for key in [KeyCode::PageDown, KeyCode::Home, KeyCode::End] {
        assert!(press(&mut pipeline, key));
        assert_eq!(offsets(&pipeline)[0], Point::ZERO);
    }
    assert!(pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed {
        keycode: KeyCode::PageDown,
        modifiers: KeyModifiers {
            shift: true,
            ..KeyModifiers::empty()
        },
    })));
    assert!(
        !selection.get().is_collapsed(),
        "Shift+PageDown extends the editor selection"
    );
    assert_eq!(offsets(&pipeline)[0], Point::ZERO);
    // A pointer-free programmatic focus handoff avoids changing the multiline
    // editor's intentional Tab-for-indentation behavior.
    let targets = pipeline.element_tree().keyboard_focus_candidates();
    for (index, key) in [(1, KeyCode::End), (2, KeyCode::PageDown)] {
        let id = targets[index];
        let tree = pipeline.element_tree_mut();
        for claim in tree.keyboard_focus_claims() {
            tree.find_element_mut(claim)
                .unwrap()
                .handle_event(&Event::Focus(crate::event::FocusEvent::Lost), Phase::Target);
        }
        tree.find_element_mut(id).unwrap().handle_event(
            &Event::Focus(crate::event::FocusEvent::Gained),
            Phase::Target,
        );
        assert!(press(&mut pipeline, key));
        assert_eq!(offsets(&pipeline)[0], Point::ZERO);
    }
    assert!(value.get() < 0.5);
    assert_eq!(single.get(), "single line");
    assert_eq!(text.get(), "line\n".repeat(50));
}

#[test]
fn modifier_only_primary_click_reports_text_hit_without_selecting_then_plain_click_selects() {
    use crate::event::{MouseButton, MouseEvent};
    use crate::views::TextViewHit;
    use core::cell::RefCell;
    let selection = state(TextSelection::collapsed(0));
    let hits = Rc::new(RefCell::new(Vec::<TextViewHit>::new()));
    let calls = hits.clone();
    let mut pipeline = pipeline(
        TextView::new(state(String::from("hello 日本")), selection.clone())
            .on_modified_click(move |hit| calls.borrow_mut().push(hit)),
    );
    let primary = KeyModifiers {
        control: !cfg!(target_os = "macos"),
        super_key: cfg!(target_os = "macos"),
        ..KeyModifiers::empty()
    };
    pipeline.handle_event(&Event::ModifiersChanged(primary));
    let press = Event::Mouse(MouseEvent::ButtonPressed {
        button: MouseButton::Left,
        x: 35.0,
        y: 20.0,
        click_count: 1,
    });
    assert!(pipeline.handle_event(&press));
    assert_eq!(hits.borrow().len(), 1);
    assert!(hits.borrow()[0].byte_offset > 0);
    assert_eq!(hits.borrow()[0].position, Point::new(35.0, 20.0));
    assert_eq!(selection.get(), TextSelection::collapsed(0));
    pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x: 75.0, y: 20.0 }));
    assert_eq!(selection.get(), TextSelection::collapsed(0));
    pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonReleased {
        button: MouseButton::Left,
        x: 75.0,
        y: 20.0,
        click_count: 1,
    }));
    pipeline.handle_event(&Event::ModifiersChanged(KeyModifiers::empty()));
    assert!(pipeline.handle_event(&press));
    assert!(selection.get().caret.byte > 0);
    assert_eq!(hits.borrow().len(), 1);
    pipeline.teardown();
}

#[test]
fn primary_modifier_uses_command_on_macos_and_control_elsewhere() {
    let control = KeyModifiers {
        control: true,
        ..KeyModifiers::empty()
    };
    let meta = KeyModifiers {
        super_key: true,
        ..KeyModifiers::empty()
    };
    assert_eq!(control.primary(), !cfg!(target_os = "macos"));
    assert_eq!(meta.primary(), cfg!(target_os = "macos"));
    assert!(!KeyModifiers::empty().primary());
}

#[test]
fn embedded_control_can_keep_tab_and_reverse_tab_without_moving_focus() {
    let focus = state(true);
    let received = Rc::new(Cell::new(0));
    let seen = received.clone();
    let control = Spacer::new()
        .frame(200.0, 80.0)
        .on_event(move |event| {
            if let Event::Keyboard(KeyEvent::Pressed {
                keycode: KeyCode::Tab,
                ..
            }) = event
            {
                seen.set(seen.get() + 1);
                return true;
            }
            false
        })
        .focusable(focus.clone())
        .tab_input(true);
    let mut pipeline = pipeline(VStack::new((
        Button::new("Before"),
        control,
        Button::new("After"),
    )));
    pipeline.render();
    let original = focused(&pipeline);
    assert!(original.is_some());
    for reverse in [false, true, false] {
        assert!(tab(&mut pipeline, reverse));
        pipeline.render();
        assert_eq!(focused(&pipeline), original);
        assert!(focus.get());
    }
    assert_eq!(received.get(), 3);
    pipeline.teardown();
}

/// The outlines of keyboard focus, which nothing else draws this wide.
fn focus_rings(element: &dyn Element) -> usize {
    let mut paint = crate::renderer::PaintContext::new();
    if let Some(object) = element.render_object() {
        object.paint_overlay(&mut paint, Point::ZERO);
    }
    let own = paint
        .commands()
        .iter()
        .filter(|command| {
            matches!(command, crate::renderer::PaintCommand::StrokeRoundedRect { stroke_width, .. }
                if *stroke_width == 2.0)
        })
        .count();
    own + element
        .children()
        .iter()
        .map(|child| focus_rings(child.as_ref()))
        .sum::<usize>()
}

#[test]
fn only_focus_from_the_keyboard_has_a_ring() {
    let click = |pipeline: &mut RenderingPipeline| {
        for event in [
            crate::event::MouseEvent::ButtonPressed {
                button: crate::event::MouseButton::Left,
                x: 20.0,
                y: 10.0,
                click_count: 1,
            },
            crate::event::MouseEvent::ButtonReleased {
                button: crate::event::MouseButton::Left,
                x: 20.0,
                y: 10.0,
                click_count: 1,
            },
        ] {
            pipeline.handle_event(&Event::Mouse(event));
        }
    };
    let rings = |pipeline: &RenderingPipeline| focus_rings(pipeline.element_tree().root().unwrap());
    let open = state(false);
    let mut pipeline = pipeline(
        VStack::new((
            Button::new("Go").frame(100.0, 40.0),
            Toggle::new(state(false)),
            Slider::new(state(0.5)),
        ))
        .alignment(crate::geometry::Alignment::Leading)
        .sheet(open.clone(), || Button::new("Done")),
    );
    click(&mut pipeline);
    assert!(focused(&pipeline).is_some());
    assert_eq!(rings(&pipeline), 0);
    for _ in 0..4 {
        assert!(tab(&mut pipeline, false));
        assert_eq!(rings(&pipeline), 1);
    }
    // It comes back with the focus after a sheet.
    open.set(true);
    pipeline.render_for_present().unwrap();
    assert_eq!(rings(&pipeline), 0);
    open.set(false);
    pipeline.render_for_present().unwrap();
    press(&mut pipeline, KeyCode::F(1));
    assert_eq!(rings(&pipeline), 1);
    click(&mut pipeline);
    assert_eq!(rings(&pipeline), 0);
}

/// A view that takes keys itself, and can be disabled from outside.
#[derive(Clone)]
struct KeyArea {
    focused: State<bool>,
    disabled: State<bool>,
    keys: Rc<Cell<u32>>,
}

impl KeyArea {
    fn new(focused: bool, disabled: bool) -> Self {
        Self {
            focused: state(focused),
            disabled: state(disabled),
            keys: Rc::default(),
        }
    }
}

impl View for KeyArea {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(crate::element::ComponentElement::new_with_builder(
            self.clone(),
            |view| {
                let keys = view.keys.clone();
                Box::new(
                    Spacer::new()
                        .frame(100.0, 40.0)
                        .focusable(view.focused.clone())
                        .on_key(move |_| {
                            keys.set(keys.get() + 1);
                            true
                        })
                        .disabled(view.disabled.get()),
                )
            },
        ))
    }
    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        vec![&self.disabled]
    }
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

#[test]
fn focusable_respects_disabled() {
    let area = KeyArea::new(false, false);
    // Counts how often the state is set, as that notifies for an equal value.
    let sets = std::sync::Arc::new(core::sync::atomic::AtomicU32::new(0));
    let count = sets.clone();
    crate::state::Listenable::subscribe_any(
        &area.focused,
        std::sync::Arc::new(move || {
            count.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        }),
    );
    let mut pipeline = pipeline(
        VStack::new((area.clone(), Toggle::new(state(false)), Spacer::new()))
            .alignment(crate::Alignment::Leading),
    );
    pipeline.render_for_present().unwrap();
    let order = pipeline.element_tree().keyboard_focus_candidates();
    assert_eq!(order.len(), 2);

    assert!(tab(&mut pipeline, false));
    assert!(area.focused.get());
    pipeline.handle_event(&Event::Keyboard(KeyEvent::Char { c: 'x' }));
    assert_eq!(area.keys.get(), 1);
    pipeline.render_for_present().unwrap();

    area.disabled.set(true);
    pipeline.render_for_present().unwrap();
    assert!(!area.focused.get());
    assert_eq!(sets.load(core::sync::atomic::Ordering::Relaxed), 2);
    assert_eq!(focused(&pipeline), None);
    let left = pipeline.element_tree().keyboard_focus_candidates();
    assert_eq!(left, order[1..]);
    // Neither Tab nor a click reaches it.
    for _ in 0..2 {
        tab(&mut pipeline, false);
        assert_eq!(focused(&pipeline), Some(order[1]));
    }
    custom_objects::press(&mut pipeline, 20, 20);
    assert_eq!(focused(&pipeline), None);

    area.disabled.set(false);
    pipeline.render_for_present().unwrap();
    assert!(!area.focused.get());
    assert_eq!(focused(&pipeline), None);
    assert_eq!(pipeline.element_tree().keyboard_focus_candidates(), order);
    custom_objects::press(&mut pipeline, 20, 20);
    assert!(area.focused.get());
    assert_eq!(focused(&pipeline), Some(order[0]));
}

#[test]
fn a_disabled_focusable_gets_the_focus_it_was_asked_for_when_enabled() {
    // Asked for before it is there, and while it is there.
    for before in [true, false] {
        let area = KeyArea::new(before, true);
        let mut pipeline = pipeline(area.clone());
        pipeline.render_for_present().unwrap();
        area.focused.set(true);
        pipeline.render_for_present().unwrap();
        assert!(area.focused.get());
        assert_eq!(focused(&pipeline), None);

        area.disabled.set(false);
        pipeline.render_for_present().unwrap();
        assert!(area.focused.get());
        assert!(focused(&pipeline).is_some());
        pipeline.handle_event(&Event::Keyboard(KeyEvent::Char { c: 'x' }));
        assert_eq!(area.keys.get(), 1);
    }
}

#[test]
fn a_disabled_focusable_leaves_the_focus_to_the_one_around_it() {
    let around = state(false);
    let area = KeyArea::new(false, false);
    let mut pipeline = pipeline(area.clone().focusable(around.clone()));
    tab(&mut pipeline, false);
    tab(&mut pipeline, false);
    pipeline.render_for_present().unwrap();
    assert_eq!((around.get(), area.focused.get()), (false, true));
    area.disabled.set(true);
    for _ in 0..3 {
        pipeline.render_for_present().unwrap();
    }
    assert!(!pipeline.has_dirty());
    assert_eq!((around.get(), area.focused.get()), (true, false));
    assert_eq!(focused_count(pipeline.element_tree().root().unwrap()), 1);
}

#[test]
fn disabling_and_moving_the_focus_at_once() {
    let first = KeyArea::new(true, false);
    let second = KeyArea::new(false, true);
    let mut pipeline = pipeline(VStack::new((first.clone(), second.clone())));
    pipeline.render_for_present().unwrap();
    assert!(first.focused.get());
    second.focused.set(true);
    second.disabled.set(false);
    first.disabled.set(true);
    for _ in 0..3 {
        pipeline.render_for_present().unwrap();
    }
    assert_eq!((first.focused.get(), second.focused.get()), (false, true));
    assert_eq!(focused_count(pipeline.element_tree().root().unwrap()), 1);
    assert!(!pipeline.has_dirty());
}

/// A render object that takes the focus with the hooks alone.
mod custom_objects {
    use super::*;
    use crate::element::{RenderObject, LayoutConstraints, RenderElement, UpdateResult};
    use crate::environment::{EnvironmentKey, IsEnabled};
    use core::cell::RefCell;

    type Log = Rc<RefCell<Vec<String>>>;

    #[derive(Clone)]
    struct Pad {
        log: Log,
        enabled: State<bool>,
        /// Whether its picture shows the focus.
        shows_focus: bool,
    }

    impl Pad {
        fn new(shows_focus: bool) -> Self {
            Self {
                log: Log::default(),
                enabled: state(true),
                shows_focus,
            }
        }

        #[track_caller]
        fn expect(&self, expected: &[&str]) {
            assert_eq!(self.log.take(), expected);
        }
    }

    impl View for Pad {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(RenderElement::new(
                self.clone(),
                PadObject {
                    pad: self.clone(),
                    focused: false,
                    size: Size::ZERO,
                },
            ))
        }
        fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
            vec![&self.enabled]
        }
        fn as_any(&self) -> &dyn core::any::Any {
            self
        }
    }

    struct PadObject {
        pad: Pad,
        focused: bool,
        size: Size,
    }

    impl PadObject {
        fn note(&self, text: String) {
            self.pad.log.borrow_mut().push(text);
        }
    }

    impl RenderObject for PadObject {
        fn accepts_focus(&self) -> bool {
            self.pad.enabled.get()
        }
        fn has_focus(&self) -> bool {
            self.focused
        }
        fn focus_changed(&mut self, focused: bool, visible: bool) -> bool {
            self.focused = focused;
            self.note(alloc::format!("focus {focused} {visible}"));
            self.pad.shows_focus
        }
        fn handle_event(&mut self, event: &Event, phase: Phase) -> bool {
            let Event::Keyboard(key) = event else {
                return false;
            };
            self.note(alloc::format!("{key:?} {phase:?}"));
            matches!(key, KeyEvent::Char { c: 'x' })
        }
        fn update(&mut self, _view: &dyn View) -> UpdateResult {
            if !self.accepts_focus() {
                self.focused = false;
            }
            UpdateResult::Updated
        }
        fn layout(&mut self, constraints: LayoutConstraints) -> Size {
            self.size = constraints.constrain(Size::new(50.0, 40.0));
            self.size
        }
        fn size(&self) -> Size {
            self.size
        }
        fn as_any(&self) -> &dyn core::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
            self
        }
    }

    pub(super) fn press(pipeline: &mut RenderingPipeline, x: i32, y: i32) {
        use crate::event::{MouseButton, MouseEvent};
        let button = MouseButton::Left;
        for event in [
            MouseEvent::ButtonPressed {
                button,
                x: x as f32,
                y: y as f32,
                click_count: 1,
            },
            MouseEvent::ButtonReleased {
                button,
                x: x as f32,
                y: y as f32,
                click_count: 1,
            },
        ] {
            pipeline.handle_event(&Event::Mouse(event));
        }
    }

    fn char(pipeline: &mut RenderingPipeline, c: char) -> bool {
        pipeline.handle_event(&Event::Keyboard(KeyEvent::Char { c }))
    }

    #[test]
    fn it_gets_tab_a_press_keys_and_the_loss() {
        // One that draws nothing differently has the focus all the same.
        for shows_focus in [false, true] {
            let pad = Pad::new(shows_focus);
            let around = Rc::new(Cell::new(0));
            let count = around.clone();
            let keyed = pad.clone().on_key(move |_| {
                count.set(count.get() + 1);
                true
            });
            let row = HStack::new((keyed, Toggle::new(state(false)))).spacing(0.0);
            let mut pipeline =
                pipeline(VStack::new((row, Spacer::new())).alignment(crate::Alignment::Leading));
            pipeline.render_for_present().unwrap();
            let order = pipeline.element_tree().keyboard_focus_candidates();
            assert_eq!(order.len(), 2);
            char(&mut pipeline, 'x');
            pad.expect(&[]);
            around.set(0);

            assert!(tab(&mut pipeline, false));
            assert_eq!(focused(&pipeline), Some(order[0]));
            pad.expect(&["focus true false", "focus true true"]);
            pipeline.render_for_present().unwrap();
            assert_eq!(focused(&pipeline), Some(order[0]));

            assert!(char(&mut pipeline, 'x'));
            assert_eq!(around.get(), 0);
            pad.expect(&["Char { c: 'x' } Target"]);
            // What it leaves goes on to the views around it.
            assert!(char(&mut pipeline, 'y'));
            assert_eq!(around.get(), 1);
            pad.expect(&["Char { c: 'y' } Target"]);

            assert!(tab(&mut pipeline, false));
            assert_eq!(focused(&pipeline), Some(order[1]));
            pad.expect(&["focus false false"]);
            pipeline.render_for_present().unwrap();
            assert_eq!(focused(&pipeline), Some(order[1]));

            press(&mut pipeline, 20, 20);
            assert_eq!(focused(&pipeline), Some(order[0]));
            pad.expect(&["focus true false"]);
            pipeline.render_for_present().unwrap();
            assert!(char(&mut pipeline, 'x'));
            pad.expect(&["Char { c: 'x' } Target"]);

            // A press beside it takes the focus away.
            press(&mut pipeline, 300, 300);
            pipeline.render_for_present().unwrap();
            assert_eq!(focused(&pipeline), None);
            pad.expect(&["focus false false"]);
        }
    }

    #[test]
    fn one_that_stops_accepting_the_focus_is_passed_over() {
        let pad = Pad::new(true);
        let mut pipeline = pipeline(HStack::new((pad.clone(), Toggle::new(state(false)))));
        assert!(tab(&mut pipeline, false));
        pad.log.take();
        pad.enabled.set(false);
        pipeline.render_for_present().unwrap();
        assert_eq!(focused(&pipeline), None);
        assert_eq!(pipeline.element_tree().keyboard_focus_candidates().len(), 1);
        char(&mut pipeline, 'x');
        pad.expect(&[]);
    }

    /// Its object is made again for each description.
    #[derive(Clone)]
    struct Remade(Pad);

    impl View for Remade {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(RenderElement::new_with_builder(self.clone(), |view| {
                RemadeObject(PadObject {
                    pad: view.0.clone(),
                    focused: false,
                    size: Size::ZERO,
                })
            }))
        }
        fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
            vec![&self.0.enabled]
        }
        fn as_any(&self) -> &dyn core::any::Any {
            self
        }
    }

    struct RemadeObject(PadObject);

    impl RenderObject for RemadeObject {
        fn accepts_focus(&self) -> bool {
            self.0.accepts_focus()
        }
        fn has_focus(&self) -> bool {
            self.0.has_focus()
        }
        fn focus_changed(&mut self, focused: bool, visible: bool) -> bool {
            self.0.focus_changed(focused, visible)
        }
        fn layout(&mut self, constraints: LayoutConstraints) -> Size {
            self.0.layout(constraints)
        }
        fn size(&self) -> Size {
            self.0.size()
        }
        fn as_any(&self) -> &dyn core::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
            self
        }
    }

    #[test]
    fn an_object_that_is_made_again_keeps_the_focus() {
        let pad = Pad::new(true);
        let mut pipeline = pipeline(VStack::new((Remade(pad.clone()), Spacer::new())));
        assert!(tab(&mut pipeline, false));
        pipeline.render_for_present().unwrap();
        pad.expect(&["focus true false", "focus true true"]);
        pad.enabled.set(true);
        pipeline.render_for_present().unwrap();
        assert!(focused(&pipeline).is_some());
        pad.expect(&["focus true false"]);
        // Nor does one get it that no longer wants it.
        pad.enabled.set(false);
        pipeline.render_for_present().unwrap();
        assert_eq!(focused(&pipeline), None);
        pad.expect(&[]);
    }

    /// Follows a disabled view around it, as the documentation says.
    #[derive(Clone)]
    struct Following(Pad);

    impl View for Following {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(RenderElement::new_with_builder(self.clone(), |view| {
                FollowingObject {
                    pad: PadObject {
                        pad: view.0.clone(),
                        focused: false,
                        size: Size::ZERO,
                    },
                    enabled: IsEnabled::current(),
                }
            }))
        }
        fn as_any(&self) -> &dyn core::any::Any {
            self
        }
    }

    struct FollowingObject {
        pad: PadObject,
        enabled: bool,
    }

    impl RenderObject for FollowingObject {
        fn accepts_focus(&self) -> bool {
            self.enabled
        }
        fn has_focus(&self) -> bool {
            self.pad.has_focus()
        }
        fn focus_changed(&mut self, focused: bool, visible: bool) -> bool {
            self.pad.focus_changed(focused, visible)
        }
        fn update(&mut self, _view: &dyn View) -> UpdateResult {
            self.enabled = IsEnabled::current();
            self.pad.focused &= self.enabled;
            UpdateResult::Updated
        }
        fn layout(&mut self, constraints: LayoutConstraints) -> Size {
            self.pad.layout(constraints)
        }
        fn size(&self) -> Size {
            self.pad.size()
        }
        fn as_any(&self) -> &dyn core::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
            self
        }
    }

    #[derive(Clone)]
    struct Around(Following, State<bool>);

    impl View for Around {
        fn create_element(&self) -> Box<dyn Element> {
            let build =
                |view: &Self| -> Box<dyn View> { Box::new(view.0.clone().disabled(view.1.get())) };
            Box::new(crate::element::ComponentElement::new_with_builder(
                self.clone(),
                build,
            ))
        }
        fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
            vec![&self.1]
        }
        fn as_any(&self) -> &dyn core::any::Any {
            self
        }
    }

    #[test]
    fn an_object_can_follow_a_disabled_view_around_it() {
        let pad = Pad::new(true);
        let disabled = state(true);
        let mut pipeline = pipeline(Around(Following(pad.clone()), disabled.clone()));
        pipeline.render_for_present().unwrap();
        assert!(!tab(&mut pipeline, false));
        pad.expect(&[]);

        disabled.set(false);
        pipeline.render_for_present().unwrap();
        assert!(tab(&mut pipeline, false));
        pad.expect(&["focus true false", "focus true true"]);

        disabled.set(true);
        pipeline.render_for_present().unwrap();
        assert_eq!(focused(&pipeline), None);
        char(&mut pipeline, 'x');
        disabled.set(false);
        pipeline.render_for_present().unwrap();
        assert_eq!(focused(&pipeline), None);
        pad.expect(&[]);
    }
}

#[test]
fn one_focus_value_on_two_controls_keeps_one_focus() {
    // A value is meant for one control at a time, but two marks with it
    // must not leave two controls focused or the value unsettled.
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Field {
        Name,
    }
    let focus = crate::state::FocusState::<Field>::new();
    let first = state(String::new());
    let second = state(String::new());
    let mut pipeline = pipeline(VStack::new((
        TextField::new(first.clone()).focused(focus.on(Field::Name)),
        TextField::new(second.clone()).focused(focus.on(Field::Name)),
    )));
    pipeline.render_for_present().unwrap();
    let candidates = pipeline.element_tree().keyboard_focus_candidates();
    assert_eq!(candidates.len(), 2);

    tab(&mut pipeline, false);
    pipeline.render_for_present().unwrap();
    assert_eq!(focused_count(pipeline.element_tree().root().unwrap()), 1);
    assert_eq!(focus.get(), Some(Field::Name));
    let after_first_tab = focused(&pipeline).unwrap();

    tab(&mut pipeline, false);
    pipeline.render_for_present().unwrap();
    assert_eq!(focused_count(pipeline.element_tree().root().unwrap()), 1);
    assert_eq!(focus.get(), Some(Field::Name));
    assert_ne!(
        focused(&pipeline),
        Some(after_first_tab),
        "Tab moves on to the other control"
    );
    assert!(candidates.contains(&after_first_tab));
    assert!(candidates.contains(&focused(&pipeline).unwrap()));

    focus.set(None);
    pipeline.render_for_present().unwrap();
    assert_eq!(focused(&pipeline), None);
    assert_eq!(focused_count(pipeline.element_tree().root().unwrap()), 0);

    // Asked for by value, the last of the controls marked with it is focused.
    focus.set(Field::Name);
    pipeline.render_for_present().unwrap();
    assert_eq!(focused(&pipeline), candidates.last().copied());
    pipeline.handle_event(&Event::Keyboard(KeyEvent::Char { c: 'a' }));
    assert_eq!(first.get(), "");
    assert_eq!(second.get(), "a");
    for _ in 0..3 {
        pipeline.render_for_present().unwrap();
    }
    assert_eq!(
        focused(&pipeline),
        candidates.last().copied(),
        "it stays settled"
    );
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum SwitchMark {
    Password,
}

/// A button that replaces the page and asks for the focus of the next one.
#[derive(Clone)]
struct PageSwitcher {
    page: State<i32>,
    focus: crate::state::FocusState<SwitchMark>,
    text: State<String>,
}

impl View for PageSwitcher {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(crate::element::ComponentElement::new_with_builder(
            self.clone(),
            |view| {
                if view.page.get() == 0 {
                    let page = view.page.clone();
                    let focus = view.focus.clone();
                    Box::new(Button::new("Next").on_click(move || {
                        page.set(1);
                        focus.set(SwitchMark::Password);
                    }))
                } else {
                    Box::new(
                        TextField::new(view.text.clone())
                            .focused(view.focus.on(SwitchMark::Password)),
                    )
                }
            },
        ))
    }

    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        vec![&self.page]
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

#[test]
fn a_focus_asked_for_while_a_press_changes_the_page_lands() {
    for by_keyboard in [true, false] {
        let focus = crate::state::FocusState::<SwitchMark>::new();
        let page = state(0);
        let text = state(String::new());
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new(
                "Keyboard focus",
                PageSwitcher {
                    page: page.clone(),
                    focus: focus.clone(),
                    text: text.clone(),
                },
            )
            .decorated(false)
            .size(Size::new(500.0, 400.0))
            .create_element(),
        );
        pipeline.layout_initial();
        pipeline.render_for_present().unwrap();
        if by_keyboard {
            tab(&mut pipeline, false);
            pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed {
                keycode: KeyCode::Space,
                modifiers: KeyModifiers::empty(),
            }));
            pipeline.handle_event(&Event::Keyboard(KeyEvent::Released {
                keycode: KeyCode::Space,
                modifiers: KeyModifiers::empty(),
            }));
        } else {
            let target = pipeline.element_tree().keyboard_focus_candidates()[0];
            let center = pipeline
                .element_tree()
                .find_element(target)
                .unwrap()
                .bounds()
                .center();
            custom_objects::press(&mut pipeline, center.x as i32, center.y as i32);
        }
        pipeline.render_for_present().unwrap();
        assert_eq!(page.get(), 1, "the press changed the page");
        assert_eq!(focus.get(), Some(SwitchMark::Password));
        assert_eq!(focused_count(pipeline.element_tree().root().unwrap()), 1);
        pipeline.handle_event(&Event::Keyboard(KeyEvent::Char { c: 'x' }));
        assert_eq!(text.get(), "x", "the new page's control has the focus");
    }
}
