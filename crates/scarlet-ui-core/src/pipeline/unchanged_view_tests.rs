//! Views that stay the same are passed over, and nothing else is.
use super::*;
use crate::element::ComponentElement;
use crate::environment::EnvironmentKey;
use crate::geometry::Size;
use crate::state::{Binding, Listenable, State, generate_state_id};
use crate::view::{View, ViewExt};
use crate::views::{ScrollView, Text, TextRenderObject, VStack};
use alloc::rc::Rc;
use core::cell::Cell;

struct Suffix;

impl EnvironmentKey for Suffix {
    type Value = &'static str;

    fn default_value() -> &'static str {
        ""
    }
}

#[derive(Clone)]
struct Row {
    name: String,
    count: State<u32>,
    builds: Rc<Cell<usize>>,
}

impl View for Row {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |row| {
            row.builds.set(row.builds.get() + 1);
            let text = alloc::format!("{} {}{}", row.name, row.count.get(), Suffix::current());
            Box::new(Text::new(text).padding(2.0))
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.count]
    }

    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        previous
            .as_any()
            .downcast_ref::<Self>()
            .is_some_and(|previous| self.name == previous.name && self.count == previous.count)
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

type Names = Vec<(&'static str, State<u32>)>;

#[derive(Clone)]
struct List {
    rows: State<Names>,
    builds: Rc<Cell<usize>>,
}

impl View for List {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |list| {
            let row = |(name, count): (&str, State<u32>)| {
                let builds = list.builds.clone();
                let name = String::from(name);
                let key = name.clone();
                Row {
                    name,
                    count,
                    builds,
                }
                .key(key)
            };
            let rows: Vec<_> = list.rows.get().into_iter().map(row).collect();
            Box::new(ScrollView::new(VStack::new(rows)))
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.rows]
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

#[derive(Clone)]
struct Around(List, State<&'static str>);

impl View for Around {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            Box::new(view.0.clone().environment::<Suffix>(view.1.get()))
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.1]
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

fn state<T>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

fn mount(view: impl View + Clone + 'static) -> RenderingPipeline {
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_root(view.create_element());
    pipeline.resize(Size::new(200.0, 200.0));
    pipeline.layout_initial();
    pipeline.render_for_present().unwrap();
    pipeline
}

fn texts(pipeline: &RenderingPipeline) -> Vec<String> {
    fn walk(element: &dyn Element, texts: &mut Vec<String>) {
        let object = element.render_object();
        if let Some(text) = object.and_then(|o| o.as_any().downcast_ref::<TextRenderObject>()) {
            texts.push(String::from(text.content()));
        }
        for child in element.children() {
            walk(child.as_ref(), texts);
        }
    }
    let mut texts = Vec::new();
    walk(pipeline.element_tree().root().unwrap(), &mut texts);
    texts
}

#[test]
fn only_rows_that_changed_are_described_again() {
    let builds = Rc::new(Cell::new(0));
    let (a, b) = (state(0), state(0));
    let list = List {
        rows: state(vec![("a", a.clone()), ("b", b.clone())]),
        builds: builds.clone(),
    };
    let suffix = state("");
    let mut pipeline = mount(Around(list.clone(), suffix.clone()));
    let mut frame = |expected: &[&str], rebuilt: usize| {
        builds.set(0);
        pipeline.render_for_present().unwrap();
        assert_eq!(texts(&pipeline), expected);
        assert_eq!(builds.get(), rebuilt, "{expected:?}");
    };

    // A row that is new, among others that are not.
    list.rows.update(|rows| rows.insert(0, ("c", state(5))));
    frame(&["c 5", "a 0", "b 0"], 1);
    // The state of one row, on its own.
    a.set(1);
    frame(&["c 5", "a 1", "b 0"], 1);
    // The state of one row in the frame that describes the list again.
    b.set(2);
    list.rows.update(|rows| rows.swap(1, 2));
    frame(&["c 5", "b 2", "a 1"], 1);
    // Another state with the value of the one before, and then only that.
    let other = state(1);
    list.rows.update(|rows| rows[2].1 = other.clone());
    frame(&["c 5", "b 2", "a 1"], 1);
    a.set(7);
    frame(&["c 5", "b 2", "a 1"], 0);
    other.set(8);
    frame(&["c 5", "b 2", "a 8"], 1);
    // What surrounds the rows is not a part of them.
    suffix.set("!");
    frame(&["c 5!", "b 2!", "a 8!"], 3);
}

/// Shows something else than itself, so that its element cannot listen for it.
#[derive(Clone)]
struct Delegate(State<u32>);

impl View for Delegate {
    fn create_element(&self) -> Box<dyn Element> {
        Text::new(alloc::format!("{}", self.0.get())).create_element()
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.0]
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

#[test]
fn a_scroll_view_listens_only_for_content_that_does_not() {
    let builds = Rc::new(Cell::new(0));
    let (a, b) = (state(0), state(0));
    let row = |name: &str, count: &State<u32>| Row {
        name: name.into(),
        count: count.clone(),
        builds: builds.clone(),
    };
    let subscribers = |state: &State<u32>| state.subscriber_count();

    let rows = vec![row("a", &a), row("b", &b)];
    let mut pipeline = mount(ScrollView::new(VStack::new(rows)));
    assert_eq!((subscribers(&a), subscribers(&b)), (1, 1));
    a.set(3);
    pipeline.render_for_present().unwrap();
    assert_eq!(texts(&pipeline), ["a 3", "b 0"]);
    drop(pipeline);

    let count = state(1);
    let content = VStack::new((Delegate(count.clone()).padding(1.0), row("a", &a)));
    let mut pipeline = mount(ScrollView::new(content));
    count.set(2);
    pipeline.render_for_present().unwrap();
    assert_eq!(texts(&pipeline), ["2", "a 3"]);
}

#[test]
fn states_are_equal_when_they_share_a_value() {
    let (a, b) = (state((1, 2)), state((1, 2)));
    assert!(a == a.clone() && a != b);
    let first = |state: &State<(i32, i32)>| -> Binding<i32> { state.bind(|pair| &mut pair.0) };
    let part = first(&a);
    assert!(part == part.clone() && part != first(&a));
}
