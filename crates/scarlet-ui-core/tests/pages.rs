//! Pages of a `TabView` or a `NavigationView` are different views.
use scarlet_ui_core::views::{NavigationLink, NavigationView, ScrollViewRenderObject};
use scarlet_ui_core::{
    event::*, generate_state_id, pipeline::RenderingPipeline, prelude::*, vstack,
};
use std::cell::Cell;
use std::rc::Rc;

type Presses = Rc<[Cell<u32>; 2]>;

/// Both pages have the same type and a button at the same place.
fn page(index: usize, presses: &Presses) -> ScrollView<impl View + Clone + use<>> {
    let presses = presses.clone();
    ScrollView::new(vstack![
        Rectangle::new().frame(100.0, 600.0),
        Button::new("Press").on_click(move || presses[index].set(presses[index].get() + 1)),
        Rectangle::new().frame(100.0, 600.0)
    ])
    .vertical()
}

fn frame(pipeline: &mut RenderingPipeline) {
    // Where the focus went is only known at the end of a frame.
    for _ in 0..2 {
        pipeline.request_redraw();
        pipeline.render_for_present().unwrap();
    }
}

fn key(pipeline: &mut RenderingPipeline, keycode: KeyCode) {
    let modifiers = KeyModifiers::empty();
    for event in [
        KeyEvent::Pressed { keycode, modifiers },
        KeyEvent::Released { keycode, modifiers },
    ] {
        pipeline.handle_event(&Event::Keyboard(event));
        frame(pipeline);
    }
}

fn offset<V: View + 'static>(pipeline: &RenderingPipeline, _: &ScrollView<V>) -> f32 {
    fn find<V: View + 'static>(element: &dyn Element) -> Option<f32> {
        element
            .render_object()
            .and_then(|object| object.as_any().downcast_ref::<ScrollViewRenderObject<V>>())
            .map(|object| object.offset().1)
            .or_else(|| (element.children().iter()).find_map(|child| find::<V>(child.as_ref())))
    }
    find::<V>(pipeline.element_tree().root().unwrap()).unwrap()
}

fn check(view: impl View + Clone + 'static, selected: State<usize>, presses: Presses) {
    let mut pipeline = RenderingPipeline::new();
    let window = Window::new("Pages", view)
        .decorated(false)
        .shadow(false)
        .size(Size::new(400.0, 300.0));
    pipeline.set_root(window.create_element());
    pipeline.layout_initial();
    frame(&mut pipeline);
    let kind = page(0, &presses);

    // Go on until the button of the page has the focus, which shows it.
    for _ in 0..8 {
        key(&mut pipeline, KeyCode::Tab);
        key(&mut pipeline, KeyCode::Enter);
        if presses[0].get() > 0 {
            break;
        }
    }
    assert_eq!(selected.get(), 0);
    assert_eq!(presses[0].get(), 1);
    assert!(offset(&pipeline, &kind) > 100.0);

    selected.set(1);
    frame(&mut pipeline);
    assert_eq!(offset(&pipeline, &kind), 0.0, "a page starts at its top");
    key(&mut pipeline, KeyCode::Enter);
    assert_eq!(presses[1].get(), 0, "nothing on the new page has the focus");
}

#[test]
fn a_tab_gives_neither_its_focus_nor_its_place_to_the_next() {
    let (selected, presses) = (State::new(generate_state_id(), 0), Presses::default());
    let tab = |index| {
        let presses = presses.clone();
        TabItem::new("Tab", move || page(index, &presses))
    };
    let tabs = TabView::with_selected_index(vec![tab(0), tab(1)], selected.clone());
    check(tabs, selected, presses);
}

#[test]
fn a_page_of_a_navigation_view_gives_neither_its_focus_nor_its_place_to_the_next() {
    let presses = Presses::default();
    let link = |index| {
        let presses = presses.clone();
        NavigationLink::new("Page", move || page(index, &presses))
    };
    let pages = NavigationView::new([link(0), link(1)]);
    let selected = pages.selected_index_state().clone();
    check(pages, selected, presses);
}
