use super::*;
use crate::element::ElementId;
use crate::geometry::Size;
use crate::pipeline::RenderingPipeline;
use crate::state::{State, generate_state_id};
use crate::view::ViewExt;
use crate::views::rebuilt::Rebuilt;
use crate::views::{Rectangle, Text, Toggle, VStack};
use alloc::string::String;

/// The elements in order: identity, type and size.
fn elements(pipeline: &RenderingPipeline) -> Vec<(ElementId, String, Size)> {
    fn collect(element: &dyn Element, out: &mut Vec<(ElementId, String, Size)>) {
        out.push((
            element.id(),
            element.type_name().into(),
            element.bounds().size,
        ));
        for child in element.children() {
            collect(child.as_ref(), out);
        }
    }
    let mut out = Vec::new();
    collect(pipeline.element_tree().root().unwrap(), &mut out);
    out
}

/// The elements without their identity.
fn shape(pipeline: &RenderingPipeline) -> Vec<(String, Size)> {
    let elements = elements(pipeline).into_iter();
    elements.map(|(_, name, size)| (name, size)).collect()
}

fn show(view: impl View) -> RenderingPipeline {
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_root(view.create_element());
    pipeline.layout_initial();
    pipeline
}

/// Show what `build` makes of `before`, then of `after`.
fn change<T: Clone + 'static, V: View>(
    before: T,
    after: T,
    build: impl Fn(T) -> V + 'static,
) -> [Vec<(ElementId, String, Size)>; 2] {
    let state = State::with_id(generate_state_id(), before);
    let mut pipeline = show(Rebuilt::new(state.clone(), build));
    let first = elements(&pipeline);
    state.set(after);
    pipeline.render();
    [first, elements(&pipeline)]
}

#[test]
fn it_adds_no_element_even_within_another() {
    let content = || {
        VStack::new((
            Text::new("a").padding(4.0),
            Toggle::new(State::default()).key(1_u64),
        ))
    };
    let plain = shape(&show(content()));
    assert_eq!(shape(&show(AnyView::new(content()))), plain);
    assert_eq!(shape(&show(AnyView::new(AnyView::new(content())))), plain);
}

#[test]
fn an_update_keeps_the_element_and_another_type_replaces_it() {
    let label = |text: &'static str| AnyView::new(Text::new(text));
    let [before, after] = change("a", "much longer", label);
    assert_eq!(before[1].0, after[1].0);
    assert!(before[1].2.width < after[1].2.width);

    let [before, after] = change(false, true, |other| {
        if other {
            AnyView::new(Rectangle::new().frame(30.0, 20.0))
        } else {
            AnyView::new(Text::new("a"))
        }
    });
    assert_ne!(before[1].0, after[1].0);
    assert_eq!(after[1].2, Size::new(30.0, 20.0));
}

#[test]
fn keys_keep_the_elements_when_the_order_changes() {
    let rows = |order: Vec<u64>| {
        VStack::new(
            order
                .into_iter()
                .map(|id| {
                    if id == 2 {
                        AnyView::new(Toggle::new(State::default()).key(id))
                    } else {
                        AnyView::new(Text::new("row").key(id))
                    }
                })
                .collect::<Vec<_>>(),
        )
    };
    let [before, after] = change(alloc::vec![1, 2, 3], alloc::vec![3, 1, 2], rows);
    let ids = |elements: &[(ElementId, String, Size)]| {
        let mut ids: Vec<_> = elements.iter().map(|element| element.0).collect();
        ids.sort();
        ids
    };
    assert_ne!(before, after);
    assert_eq!(ids(&before), ids(&after));
}

#[test]
fn a_chain_of_layout_modifiers_goes_through_it() {
    let content = || Text::new("a").padding(4.0).frame(50.0, 40.0);
    let plain = shape(&show(VStack::new((content().padding(1.0),))));
    let erased = shape(&show(VStack::new((AnyView::new(content()).padding(1.0),))));
    assert_eq!(erased, plain);
    assert_eq!(erased[1].1, Size::new(52.0, 42.0));

    // From one modifier to another, to none, and back. A chain that begins
    // later stays an element of its own, so only the ends are compared.
    let build = |kind: u8| {
        let content = match kind {
            0 => AnyView::new(Text::new("a").padding(4.0)),
            1 => AnyView::new(Text::new("a").frame(50.0, 40.0)),
            _ => AnyView::new(Rectangle::new().frame(9.0, 7.0).key(1_u64)),
        };
        VStack::new((content.padding(1.0),))
    };
    let ends = |elements: Vec<(String, Size)>| [elements[2].1, elements.last().unwrap().1];
    for (from, to) in [(0, 1), (1, 0), (1, 2), (2, 1), (2, 0)] {
        let [_, after] = change(from, to, build);
        let fresh = shape(&show(Rebuilt::new(
            State::with_id(generate_state_id(), to),
            build,
        )));
        let after = after
            .into_iter()
            .map(|(_, name, size)| (name, size))
            .collect();
        assert_eq!(ends(after), ends(fresh), "{from} to {to}");
    }
}

#[test]
fn an_unchanged_content_is_recognized() {
    let text = |text| AnyView::new(Text::new(text));
    assert!(text("a").is_unchanged_from(&text("a")));
    assert!(text("a").is_unchanged_from(&Text::new("a")));
    assert!(!text("a").is_unchanged_from(&text("b")));
    let boxed: Box<dyn View> = Box::new(Text::new("a"));
    assert!(AnyView::from(boxed).is_unchanged_from(&text("a")));
}
