use super::*;
use crate::event::{KeyCode, KeyModifiers, Shortcut};
use crate::state::State;
use crate::view::{View, ViewExt};
use crate::views::{
    AnyView, Button, Rectangle, ScrollView, Text, TextField, Toggle, VStack, Window,
};
use alloc::string::String;
use alloc::sync::Arc;
use core::sync::atomic::{AtomicUsize, Ordering};

fn state<T>(value: T) -> State<T> {
    State::new(value)
}

fn window(view: impl View + Clone + 'static) -> RenderingPipeline {
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_root(
        Window::new("Keys", view)
            .decorated(false)
            .size(Size::new(300.0, 300.0))
            .create_element(),
    );
    pipeline.layout_initial();
    pipeline.render_for_present().unwrap();
    pipeline
}

const NONE: KeyModifiers = KeyModifiers::empty();

fn primary() -> KeyModifiers {
    KeyModifiers {
        control: !cfg!(target_os = "macos"),
        super_key: cfg!(target_os = "macos"),
        ..NONE
    }
}

fn down(pipeline: &mut RenderingPipeline, keycode: KeyCode, modifiers: KeyModifiers) -> bool {
    let handled = pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
    pipeline.render_for_present().unwrap();
    handled
}

fn press(pipeline: &mut RenderingPipeline, keycode: KeyCode, modifiers: KeyModifiers) -> bool {
    let handled = down(pipeline, keycode, modifiers);
    pipeline.handle_event(&Event::Keyboard(KeyEvent::Released { keycode, modifiers }));
    handled
}

fn counter() -> (Arc<AtomicUsize>, impl Fn() + Clone + Send + Sync + 'static) {
    let count = Arc::new(AtomicUsize::new(0));
    let counted = count.clone();
    (count, move || {
        counted.fetch_add(1, Ordering::Relaxed);
    })
}

fn count(count: &Arc<AtomicUsize>) -> usize {
    count.load(Ordering::Relaxed)
}

fn focused_bounds(pipeline: &RenderingPipeline) -> Option<Rect> {
    let tree = pipeline.accessibility_tree();
    tree.node(tree.focus).map(|node| node.bounds)
}

#[test]
fn shortcuts_compare_keys_and_modifiers() {
    let shift = KeyModifiers {
        shift: true,
        ..primary()
    };
    let save = Shortcut::primary('s');
    assert!(save.matches(KeyCode::Char('s'), primary()));
    assert!(save.matches(KeyCode::Char('S'), primary()), "caps lock");
    assert!(!save.matches(KeyCode::Char('s'), NONE));
    assert!(!save.matches(KeyCode::Char('S'), shift));
    assert!(save.shift().matches(KeyCode::Char('S'), shift));
    assert!(Shortcut::primary('+').matches(KeyCode::Char('+'), shift));
    assert!(Shortcut::key(KeyCode::F(5)).matches(KeyCode::F(5), NONE));
    let both = KeyModifiers {
        control: true,
        super_key: true,
        ..NONE
    };
    assert!(!save.matches(KeyCode::Char('s'), both));
    #[cfg(not(target_os = "macos"))]
    {
        assert_eq!(String::from(save.shift().alt()), "Ctrl+Alt+Shift+S");
        assert_eq!(String::from(Shortcut::key(KeyCode::F(5))), "F5");
    }
}

#[test]
fn a_shortcut_presses_its_button_once_per_press() {
    let (saved, save) = counter();
    let enabled = state(true);
    let mut pipeline = window(crate::views::rebuilt::Rebuilt::new(
        enabled.clone(),
        move |enabled: bool| {
            Button::new("Save")
                .on_click(save.clone())
                .enabled(enabled)
                .keyboard_shortcut(Shortcut::primary('s'))
        },
    ));
    let s = KeyCode::Char('s');
    assert!(crate::event::shortcut_is_registered(s, primary(), true));
    for _ in 0..3 {
        down(&mut pipeline, s, primary());
    }
    #[cfg(not(target_os = "macos"))]
    assert_eq!(count(&saved), 1, "repeats of a held key do nothing");
    press(&mut pipeline, s, primary());
    let before = count(&saved);
    assert!(press(&mut pipeline, s, primary()));
    assert_eq!(count(&saved), before + 1);
    assert!(!press(&mut pipeline, s, NONE));
    enabled.set(false);
    pipeline.render_for_present().unwrap();
    assert!(!press(&mut pipeline, s, primary()));
    assert_eq!(count(&saved), before + 1);
}

#[test]
fn an_action_rests_in_a_disabled_or_removed_view() {
    let (used, act) = counter();
    let step = state(0);
    let mut pipeline = window(crate::views::rebuilt::Rebuilt::new(
        step.clone(),
        move |step: i32| {
            let act = act.clone();
            (step < 2).then(|| {
                Text::new("Player")
                    .on_shortcut(Shortcut::key(KeyCode::F(9)), act)
                    .environment::<crate::environment::IsEnabled>(step == 0)
            })
        },
    ));
    for expected in [true, false, false] {
        assert_eq!(press(&mut pipeline, KeyCode::F(9), NONE), expected);
        step.update(|step| *step += 1);
        pipeline.render_for_present().unwrap();
    }
    assert_eq!(count(&used), 1);
}

#[test]
fn text_keeps_the_keys_it_edits_with() {
    let text = state(String::from("abc"));
    let (used, act) = counter();
    let (main, submit) = counter();
    let mut pipeline = window(VStack::new((
        TextField::new(text.clone()).keyboard_shortcut(Shortcut::primary('f')),
        Text::new("Rest")
            .on_shortcut(Shortcut::key(KeyCode::Char('x')), act.clone())
            .on_shortcut(Shortcut::key(KeyCode::Delete), act.clone())
            .on_shortcut(Shortcut::primary('b'), act),
        Button::new("Send")
            .on_click(submit)
            .keyboard_shortcut(Shortcut::DEFAULT_ACTION),
    )));
    assert!(press(&mut pipeline, KeyCode::Char('x'), NONE));
    assert_eq!(count(&used), 1);
    assert!(pipeline.focused_text_input_state().is_none());
    assert!(press(&mut pipeline, KeyCode::Char('f'), primary()));
    assert!(pipeline.focused_text_input_state().is_some());
    assert!(!press(&mut pipeline, KeyCode::Char('x'), NONE));
    press(&mut pipeline, KeyCode::Delete, NONE);
    assert_eq!(count(&used), 1);
    press(&mut pipeline, KeyCode::Char('b'), primary());
    assert_eq!(count(&used), 2);
    // The field has no use for Enter.
    press(&mut pipeline, KeyCode::Enter, NONE);
    assert_eq!(count(&main), 1);
}

#[test]
fn a_field_that_submits_keeps_enter() {
    let (submitted, submit) = counter();
    let (main, send) = counter();
    let mut pipeline = window(VStack::new((
        TextField::new(state(String::new())).on_submit(submit),
        Button::new("Send")
            .on_click(send)
            .keyboard_shortcut(Shortcut::DEFAULT_ACTION),
    )));
    press(&mut pipeline, KeyCode::Tab, NONE);
    press(&mut pipeline, KeyCode::Enter, NONE);
    assert_eq!((count(&submitted), count(&main)), (1, 0));
}

#[test]
fn a_sheet_covers_the_shortcuts_of_the_window() {
    let open = state(false);
    let (below, act_below) = counter();
    let (above, act_above) = counter();
    let (chosen, choose) = counter();
    let n = Shortcut::primary('n');
    let view = Button::new("New")
        .on_click(act_below)
        .keyboard_shortcut(n)
        .sheet(open.clone(), move || {
            VStack::new((
                TextField::new(state(String::new())),
                Button::new("Next")
                    .on_click(act_above.clone())
                    .keyboard_shortcut(n),
                Button::new("Done")
                    .on_click(choose.clone())
                    .keyboard_shortcut(Shortcut::DEFAULT_ACTION),
                Button::new("Back")
                    .on_click(choose.clone())
                    .keyboard_shortcut(Shortcut::CANCEL_ACTION),
            ))
        });
    let mut pipeline = window(view);
    press(&mut pipeline, KeyCode::Char('n'), primary());
    assert_eq!((count(&below), count(&above)), (1, 0));
    open.set(true);
    pipeline.render_for_present().unwrap();
    pipeline.advance_animations(core::time::Duration::from_secs(1));
    press(&mut pipeline, KeyCode::Char('n'), primary());
    assert_eq!((count(&below), count(&above)), (1, 1));
    // Its buttons answer Enter and Escape before the sheet does, whether
    // something in it has the focus or not.
    for total in [2, 4] {
        press(&mut pipeline, KeyCode::Enter, NONE);
        press(&mut pipeline, KeyCode::Escape, NONE);
        assert_eq!(count(&chosen), total);
        assert!(open.get());
        press(&mut pipeline, KeyCode::Tab, NONE);
    }
}

#[test]
fn tab_scrolls_to_controls_out_of_view_and_back() {
    let rows: alloc::vec::Vec<_> = (0..30)
        .map(|row| Button::new(alloc::format!("Row {row}")).frame(200.0, 40.0))
        .collect();
    let mut pipeline = window(ScrollView::new(VStack::new(rows)));
    assert_eq!(
        pipeline.element_tree().keyboard_focus_candidates().len(),
        30
    );
    for step in 0..31 {
        press(&mut pipeline, KeyCode::Tab, NONE);
        let bounds = focused_bounds(&pipeline).unwrap();
        assert!(
            bounds.top() >= 0.0 && bounds.bottom() <= 300.0,
            "step {step}: {bounds:?}"
        );
    }
}

#[test]
fn tab_reaches_through_nested_scroll_views() {
    let inner = ScrollView::new(VStack::new((
        Text::new("Top").frame(200.0, 300.0),
        Toggle::new(state(false)),
    )))
    .frame(200.0, 100.0);
    let mut pipeline = window(ScrollView::new(VStack::new((
        Text::new("Top").frame(200.0, 600.0),
        inner,
    ))));
    press(&mut pipeline, KeyCode::Tab, NONE);
    let bounds = focused_bounds(&pipeline).unwrap();
    assert!(
        bounds.top() >= 0.0 && bounds.bottom() <= 300.0,
        "{bounds:?}"
    );
}

fn on_key_rests_while_disabled<V: View + Clone + 'static>(
    make: impl Fn(bool, State<bool>, Arc<AtomicUsize>) -> V + 'static,
) {
    let hits = Arc::new(AtomicUsize::new(0));
    let enabled = state(true);
    let focused = state(false);
    let hits_in_build = hits.clone();
    let focused_in_build = focused.clone();
    let root = crate::views::rebuilt::Rebuilt::new(enabled.clone(), move |on: bool| {
        make(on, focused_in_build.clone(), hits_in_build.clone())
    });
    let mut pipeline = window(root);
    let x = KeyCode::Char('x');
    press(&mut pipeline, KeyCode::Tab, NONE);
    let before = hits.load(Ordering::Relaxed);
    press(&mut pipeline, x, NONE);
    assert!(
        hits.load(Ordering::Relaxed) > before,
        "an unused key reaches on_key while the view is enabled"
    );

    enabled.set(false);
    pipeline.render_for_present().unwrap();
    let before = hits.load(Ordering::Relaxed);
    press(&mut pipeline, x, NONE);
    assert_eq!(
        hits.load(Ordering::Relaxed),
        before,
        "no key reaches on_key while the view it wraps is disabled"
    );

    // Asking for the focus meanwhile does not bring the keys back.
    focused.set(true);
    pipeline.render_for_present().unwrap();
    press(&mut pipeline, x, NONE);
    assert_eq!(
        hits.load(Ordering::Relaxed),
        before,
        "no key reaches on_key while the view it wraps is disabled"
    );
}

#[test]
fn an_on_key_around_a_disabled_view_rests() {
    use crate::event::KeyEvent;
    on_key_rests_while_disabled(|on, focused, hits| {
        let seen = hits.clone();
        Text::new("Label")
            .frame(200.0, 100.0)
            .focusable(focused)
            .on_key(move |_event: KeyEvent| {
                seen.fetch_add(1, Ordering::Relaxed);
                false
            })
            .disabled(!on)
    });
    on_key_rests_while_disabled(|on, focused, hits| {
        let seen = hits.clone();
        Text::new("Label")
            .frame(200.0, 100.0)
            .focusable(focused)
            .disabled(!on)
            .on_key(move |_event: KeyEvent| {
                seen.fetch_add(1, Ordering::Relaxed);
                false
            })
    });
    on_key_rests_while_disabled(|on, _focused, hits| {
        let seen = hits.clone();
        Button::new("B")
            .enabled(on)
            .on_key(move |_event: KeyEvent| {
                seen.fetch_add(1, Ordering::Relaxed);
                false
            })
    });
}

/// Elements looked at to find the focus while a modifier changes and while its key
/// goes down or up, and how often the field was told. The field is above `rows` rows.
fn modifier_visits(rows: usize, focused: bool) -> (usize, usize, usize) {
    let hits = Arc::new(AtomicUsize::new(0));
    let told = hits.clone();
    let field = TextField::new(state(String::new()))
        .frame(100.0, 40.0)
        .on_modifiers_changed(move |_| {
            told.fetch_add(1, Ordering::Relaxed);
        });
    let mut lines = alloc::vec![AnyView::new(field)];
    lines.extend((0..rows).map(|_| {
        AnyView::new(
            Rectangle::new()
                .fill(crate::color::Color::RED)
                .frame(100.0, 10.0),
        )
    }));
    let mut pipeline = window(VStack::new(lines).spacing(0.0));
    if focused {
        // The field is the only tab stop.
        assert!(press(&mut pipeline, KeyCode::Tab, NONE));
    }
    for _ in 0..4 {
        pipeline.render_for_present().unwrap();
        if !pipeline.has_dirty() {
            break;
        }
    }
    let shift = KeyModifiers {
        shift: true,
        ..NONE
    };
    // The press before may have moved the focus: the first event after it looks at
    // the whole tree once.
    pipeline.handle_event(&Event::ModifiersChanged(NONE));
    crate::element::tree::reset_tree_visits();
    pipeline.handle_event(&Event::ModifiersChanged(shift));
    let on_modifiers = crate::element::tree::take_tree_visits();
    let mut on_key = 0;
    for event in [
        KeyEvent::Pressed {
            keycode: KeyCode::Unknown,
            modifiers: shift,
        },
        KeyEvent::Released {
            keycode: KeyCode::Unknown,
            modifiers: NONE,
        },
        KeyEvent::Pressed {
            keycode: KeyCode::Unknown,
            modifiers: shift,
        },
        KeyEvent::Released {
            keycode: KeyCode::Unknown,
            modifiers: NONE,
        },
    ] {
        crate::element::tree::reset_tree_visits();
        pipeline.handle_event(&Event::Keyboard(event));
        on_key = on_key.max(crate::element::tree::take_tree_visits());
    }
    (on_modifiers, on_key, hits.load(Ordering::Relaxed))
}

#[test]
fn a_modifier_change_does_not_walk_the_tree() {
    let (small_modifiers, small_key, _) = modifier_visits(5, true);
    let (large_modifiers, large_key, told) = modifier_visits(3000, true);
    let (large_unfocused, _, _) = modifier_visits(3000, false);
    eprintln!(
        "modifier visits: small modifiers={small_modifiers} key={small_key}; \
         large modifiers={large_modifiers} key={large_key} unfocused={large_unfocused}; told={told}"
    );
    assert_eq!(
        told, 4,
        "the focused field is told of each held shift and release"
    );
    assert!(
        large_modifiers <= small_modifiers + 64,
        "a modifier change visits a few elements however many rows there are: \
         small={small_modifiers} large={large_modifiers}"
    );
    assert!(
        large_key <= small_key + 64,
        "a shift key press looks for the focus on its path only: \
         small={small_key} large={large_key}"
    );
    assert!(
        large_unfocused <= small_modifiers + 64,
        "a modifier change with nothing focused visits no rows: {large_unfocused}"
    );
}
