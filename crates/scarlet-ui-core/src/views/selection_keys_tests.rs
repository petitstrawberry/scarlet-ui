use super::*;
use crate::color::Color;
use crate::event::Event;
use crate::pipeline::RenderingPipeline;
use crate::views::{Button, GridView, ListView, Rectangle, VStack, Window};

fn state<T>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

fn press(pipeline: &mut RenderingPipeline, keycode: KeyCode) -> bool {
    let modifiers = KeyModifiers::empty();
    let handled = pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
    pipeline.handle_event(&Event::Keyboard(KeyEvent::Released { keycode, modifiers }));
    pipeline.render_for_present().unwrap();
    handled
}

fn window(view: impl View + Clone + 'static) -> RenderingPipeline {
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_root(
        Window::new("List", view)
            .decorated(false)
            .size(Size::new(300.0, 300.0))
            .create_element(),
    );
    pipeline.layout_initial();
    pipeline.render_for_present().unwrap();
    pipeline
}

fn offset(pipeline: &RenderingPipeline) -> f32 {
    fn find(element: &dyn Element) -> Option<f32> {
        element
            .accessibility()
            .and_then(|info| info.properties.scroll)
            .map(|scroll| scroll.offset.y)
            .or_else(|| element.children().iter().find_map(|c| find(c.as_ref())))
    }
    find(pipeline.element_tree().root().unwrap()).unwrap()
}

#[test]
fn keys_step_through_rows_of_any_width() {
    let at = |count, columns| Layout {
        count,
        columns,
        page: 3,
    };
    use KeyCode::*;
    let list = at(20, 1);
    for (from, key, to) in [
        (None, Down, Some(0)),
        (None, Up, Some(19)),
        (Some(25), Down, Some(0)),
        (Some(4), Down, Some(5)),
        (Some(19), Down, Some(19)),
        (Some(0), Up, Some(0)),
        (Some(4), PageDown, Some(7)),
        (Some(1), PageUp, Some(0)),
        (Some(4), Home, Some(0)),
        (Some(4), End, Some(19)),
        (Some(4), Left, None),
        (Some(4), Char('x'), None),
    ] {
        assert_eq!(list.step(from, key), to, "{from:?} {key:?}");
    }
    // 0..=3, 4..=7, 8..=9
    let grid = at(10, 4);
    for (from, key, to) in [
        (1, Right, 2),
        (3, Right, 4),
        (4, Left, 3),
        (1, Down, 5),
        (7, Down, 9),
        (9, Down, 9),
        (9, Up, 5),
        (9, Right, 9),
        (7, PageUp, 3),
    ] {
        assert_eq!(grid.step(Some(from), key), Some(to), "{from} {key:?}");
    }
    assert_eq!(at(0, 1).step(None, Down), None);
}

#[test]
fn a_list_is_one_tab_stop_that_keeps_the_selection_in_view() {
    let selected = state(None);
    let activated = state(None);
    let opened = activated.clone();
    let list = ListView::new(
        state((0..100).collect::<Vec<i32>>()),
        selected.clone(),
        30.0,
        |_, _, _| Rectangle::new().fill(Color::RED),
    )
    .keyboard_selection(true)
    .on_activate(move |index| opened.set(Some(index)));
    let mut pipeline = window(VStack::new((Button::new("Before"), list)));
    assert_eq!(pipeline.element_tree().keyboard_focus_candidates().len(), 2);
    assert!(!press(&mut pipeline, KeyCode::Down), "nothing has focus");
    press(&mut pipeline, KeyCode::Tab);
    press(&mut pipeline, KeyCode::Tab);
    assert_eq!(selected.get(), None);
    assert!(!press(&mut pipeline, KeyCode::Enter));
    for _ in 0..3 {
        assert!(press(&mut pipeline, KeyCode::Down));
    }
    assert_eq!(selected.get(), Some(2));
    assert_eq!(offset(&pipeline), 0.0);
    assert!(press(&mut pipeline, KeyCode::End));
    assert_eq!(selected.get(), Some(99));
    let end = offset(&pipeline);
    assert!(end > 2000.0);
    // Leaving and coming back does not scroll.
    press(&mut pipeline, KeyCode::Tab);
    press(&mut pipeline, KeyCode::Tab);
    assert_eq!(offset(&pipeline), end);
    assert!(press(&mut pipeline, KeyCode::PageUp));
    let page = 99 - selected.get().unwrap();
    assert!((5..=9).contains(&page), "{page}");
    assert!(press(&mut pipeline, KeyCode::Enter));
    assert_eq!(activated.get(), selected.get());
}

#[test]
fn focus_stays_when_the_list_is_described_anew() {
    let (selected, items) = (state(Some(0)), state(vec![1, 2, 3]));
    let width = state(200.0);
    let (list_selected, list_items) = (selected.clone(), items.clone());
    let view = crate::views::rebuilt::Rebuilt::new(width.clone(), move |width: f32| {
        ListView::new(
            list_items.clone(),
            list_selected.clone(),
            30.0,
            |_, _, _| Rectangle::new().fill(Color::RED),
        )
        .keyboard_selection(true)
        .frame(width, 200.0)
    });
    let mut pipeline = window(view);
    press(&mut pipeline, KeyCode::Tab);
    press(&mut pipeline, KeyCode::Down);
    width.set(250.0);
    pipeline.render_for_present().unwrap();
    press(&mut pipeline, KeyCode::Down);
    assert_eq!(selected.get(), Some(2));
    // Items that are gone cannot be selected.
    items.set(vec![1, 2]);
    pipeline.render_for_present().unwrap();
    press(&mut pipeline, KeyCode::Up);
    assert_eq!(selected.get(), Some(1));
}

#[test]
fn a_grid_moves_by_the_columns_that_fit() {
    let selected = state(Some(0));
    let grid = GridView::new(
        state((0..100).collect::<Vec<i32>>()),
        selected.clone(),
        8,
        50.0,
        |_, _, _| Rectangle::new().fill(Color::RED),
    )
    .spacing(0.0)
    .minimum_cell_width(100.0)
    .keyboard_selection(true);
    let mut pipeline = window(grid);
    press(&mut pipeline, KeyCode::Tab);
    press(&mut pipeline, KeyCode::Down);
    assert_eq!(selected.get(), Some(3));
    press(&mut pipeline, KeyCode::Right);
    assert_eq!(selected.get(), Some(4));
    press(&mut pipeline, KeyCode::PageDown);
    assert_eq!(selected.get(), Some(22));
    assert!(offset(&pipeline) > 0.0);
}

/// A list that is described again when `changed` is set, in a view that
/// `disabled` disables.
#[derive(Clone)]
struct Owner {
    disabled: State<bool>,
    changed: State<u32>,
    selected: State<Option<usize>>,
    outer: bool,
}

impl View for Owner {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(crate::element::ComponentElement::new_with_builder(
            self.clone(),
            |view| {
                if view.outer {
                    let inner = Owner {
                        outer: false,
                        ..view.clone()
                    };
                    return Box::new(inner.disabled(view.disabled.get()));
                }
                let rows = state(vec![1, 2, 3]);
                Box::new(
                    ListView::new(rows, view.selected.clone(), 30.0, |_, _, _| {
                        Rectangle::new().fill(Color::RED)
                    })
                    .keyboard_selection(true),
                )
            },
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        if self.outer {
            vec![&self.disabled]
        } else {
            vec![&self.changed]
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[test]
fn a_disabled_list_gives_up_the_focus() {
    for changes in [false, true] {
        let owner = Owner {
            disabled: state(false),
            changed: state(0),
            selected: state(None),
            outer: true,
        };
        let mut pipeline = window(owner.clone());
        press(&mut pipeline, KeyCode::Tab);
        assert!(press(&mut pipeline, KeyCode::Down));
        assert_eq!(owner.selected.get(), Some(0));

        if changes {
            owner.changed.set(1);
        }
        owner.disabled.set(true);
        pipeline.render_for_present().unwrap();
        pipeline.render_for_present().unwrap();
        assert!(!pipeline.has_dirty());
        let tree = pipeline.element_tree();
        assert!(tree.keyboard_focus_candidates().is_empty());
        assert!(!press(&mut pipeline, KeyCode::Down));
        assert_eq!(owner.selected.get(), Some(0));
        owner.changed.set(2);
        pipeline.render_for_present().unwrap();

        owner.disabled.set(false);
        pipeline.render_for_present().unwrap();
        let tree = pipeline.element_tree();
        assert!(tree.keyboard_focus_claims().is_empty(), "{changes}");
        press(&mut pipeline, KeyCode::Tab);
        assert!(press(&mut pipeline, KeyCode::Down));
        assert_eq!(owner.selected.get(), Some(1));
    }
}
