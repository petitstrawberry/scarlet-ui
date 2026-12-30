use crate::element::{ComponentElement, Element, ElementTree, LayoutConstraints};
use crate::geometry::Size;
use crate::pipeline::RenderingPipeline;
use crate::prelude::*;
use crate::state::generate_state_id;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::any::Any;
use core::cell::RefCell;
use core::time::Duration;

/// What was reported so far.
#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    fn note(&self, text: impl Into<String>) -> Box<dyn Fn()> {
        let (log, text) = (self.clone(), text.into());
        Box::new(move || log.0.borrow_mut().push(text.clone()))
    }

    #[track_caller]
    fn expect(&self, expected: &[&str]) {
        assert_eq!(self.0.take(), expected);
    }

    fn watch(&self, view: impl View + Clone, name: &str) -> Shared {
        Shared(Rc::new(
            view.on_appear(self.note(alloc::format!("+{name}")))
                .on_disappear(self.note(alloc::format!("-{name}"))),
        ))
    }
}

/// Leaves the type of a view out of the types of the tests.
#[derive(Clone)]
struct Shared(Rc<dyn View>);

impl View for Shared {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            view.0.clone_view()
        }))
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Describes its content from a state.
struct Host<T> {
    state: State<T>,
    body: Rc<dyn Fn(T) -> Box<dyn View>>,
}

impl<T: Clone + Send + Sync + 'static> Clone for Host<T> {
    fn clone(&self) -> Self {
        Self {
            state: self.state.clone(),
            body: self.body.clone(),
        }
    }
}

impl<T: Clone + Send + Sync + 'static> View for Host<T> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |host| {
            (host.body)(host.state.get())
        }))
    }
    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.state]
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn state<T: Clone + Send + Sync + 'static>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

fn host<T: Clone + Send + Sync + 'static, V: View>(
    state: &State<T>,
    body: impl Fn(T) -> V + 'static,
) -> Host<T> {
    Host {
        state: state.clone(),
        body: Rc::new(move |value| Box::new(body(value))),
    }
}

fn mounted(view: impl View + Clone) -> RenderingPipeline {
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_root(
        Window::new("Test", view)
            .decorated(false)
            .size(Size::new(200.0, 100.0))
            .create_element(),
    );
    pipeline
}

fn start(view: impl View + Clone) -> RenderingPipeline {
    let mut pipeline = mounted(view);
    pipeline.layout_initial();
    frame(&mut pipeline);
    pipeline
}

fn frame(pipeline: &mut RenderingPipeline) {
    pipeline.render_for_present().unwrap();
}

#[test]
fn a_view_appears_in_the_first_frame_and_disappears_with_the_window() {
    let log = Log::default();
    let mut pipeline = mounted(log.watch(Text::new("Text"), "text"));
    pipeline.layout_initial();
    // The window of the platform does not exist yet.
    log.expect(&[]);
    frame(&mut pipeline);
    log.expect(&["+text"]);
    pipeline.request_redraw();
    frame(&mut pipeline);
    log.expect(&[]);
    drop(pipeline);
    log.expect(&["-text"]);
}

#[test]
fn a_tree_without_a_pipeline_tells_as_well() {
    let log = Log::default();
    let constraints = LayoutConstraints::loose(200.0, 100.0);
    let mut tree = ElementTree::new();
    tree.set_root(log.watch(Text::new("First"), "first").create_element());
    log.expect(&[]);
    tree.layout(constraints);
    tree.layout(constraints);
    log.expect(&["+first"]);
    tree.set_root(log.watch(Text::new("Second"), "second").create_element());
    log.expect(&["-first"]);
    // It never came to a layout.
    tree.clear_root();
    log.expect(&[]);
}

#[test]
fn a_view_that_goes_before_the_update_ends_was_never_there() {
    let log = Log::default();
    let mut pipeline = mounted(log.watch(Text::new("Text"), "text"));
    pipeline.layout_initial();
    drop(pipeline);
    log.expect(&[]);
    // Nor does it come later.
    assert!(!crate::after_update::run_after_update());
}

#[test]
fn an_update_is_no_appearance_and_brings_the_latest_action() {
    let log = Log::default();
    let count = state(0);
    let body = {
        let log = log.clone();
        move |count: i32| log.watch(Text::new("Text"), &alloc::format!("{count}"))
    };
    let mut pipeline = mounted(host(&count, body));
    pipeline.layout_initial();
    // Described again between the first layout and the end of the update.
    count.set(1);
    frame(&mut pipeline);
    log.expect(&["+1"]);
    count.set(2);
    frame(&mut pipeline);
    log.expect(&[]);
    drop(pipeline);
    log.expect(&["-2"]);
}

#[test]
fn another_key_is_another_view() {
    let log = Log::default();
    let id = state(1_u32);
    let body = {
        let log = log.clone();
        move |id: u32| {
            VStack::new((log
                .watch(Text::new("Text"), &alloc::format!("{id}"))
                .key(id),))
        }
    };
    let mut pipeline = start(host(&id, body));
    log.expect(&["+1"]);
    id.set(2);
    frame(&mut pipeline);
    let mut told = log.0.take();
    told.sort();
    assert_eq!(told, ["+2", "-1"]);
}

#[test]
fn inner_views_come_and_go_before_outer_ones() {
    let log = Log::default();
    let show = state(false);
    let body = {
        let log = log.clone();
        move |show: bool| {
            show.then(|| {
                let inner = log.watch(Text::new("Text"), "inner");
                log.watch(inner.padding(4.0), "outer")
            })
        }
    };
    let mut pipeline = start(host(&show, body));
    log.expect(&[]);
    show.set(true);
    frame(&mut pipeline);
    log.expect(&["+inner", "+outer"]);
    show.set(false);
    frame(&mut pipeline);
    log.expect(&["-inner", "-outer"]);
}

fn fading(log: &Log, inside: bool) -> (State<bool>, RenderingPipeline) {
    let show = state(true);
    let log = log.clone();
    let body = move |show: bool| {
        let fade = Transition::opacity();
        VStack::new((show.then(|| {
            // It does not matter which of the two is outside.
            let text = Text::new("Text");
            if inside {
                Shared(Rc::new(log.watch(text, "text").transition(fade)))
            } else {
                Shared(Rc::new(
                    text.transition(fade)
                        .on_appear(log.note("+text"))
                        .on_disappear(log.note("-text")),
                ))
            }
        }),))
    };
    let pipeline = start(host(&show, body));
    (show, pipeline)
}

fn animated(show: &State<bool>, value: bool) {
    let animation = Animation::linear(Duration::from_millis(100));
    with_animation(animation, || show.set(value));
}

fn tick(pipeline: &mut RenderingPipeline) {
    pipeline.advance_visual_animations(Duration::from_millis(60));
    frame(pipeline);
}

#[test]
fn a_view_disappears_at_the_end_of_its_removal_animation() {
    for inside in [false, true] {
        let log = Log::default();
        let (show, mut pipeline) = fading(&log, inside);
        log.expect(&["+text"]);
        animated(&show, false);
        frame(&mut pipeline);
        tick(&mut pipeline);
        log.expect(&[]);
        tick(&mut pipeline);
        frame(&mut pipeline);
        log.expect(&["-text"]);
    }
}

#[test]
fn a_view_that_returns_during_its_removal_never_left() {
    for inside in [false, true] {
        let log = Log::default();
        let (show, mut pipeline) = fading(&log, inside);
        log.expect(&["+text"]);
        animated(&show, false);
        frame(&mut pipeline);
        tick(&mut pipeline);
        animated(&show, true);
        frame(&mut pipeline);
        for _ in 0..4 {
            tick(&mut pipeline);
        }
        log.expect(&[]);
        assert!(!pipeline.has_visual_animation());
    }
}

#[test]
fn rows_of_a_lazy_list_come_and_go_as_it_scrolls() {
    let log = Log::default();
    let rows = log.clone();
    let list = LazyVStack::new(100, 20.0, move |index| {
        rows.watch(Text::new("Row"), &alloc::format!("{index}"))
    });
    let mut pipeline = start(ScrollView::new(list).vertical());
    let first = log.0.take();
    assert!(first.contains(&String::from("+0")), "{first:?}");
    assert!(first.len() < 60, "{first:?}");
    pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
        x: 50.0,
        y: 50.0,
        delta_x: 0.0,
        delta_y: -1000.0,
        phase: WheelPhase::Moved,
        source: ScrollSource::Trackpad,
    }));
    frame(&mut pipeline);
    let then = log.0.take();
    assert!(then.contains(&String::from("-0")), "{then:?}");
    let came = then.iter().filter(|text| text.starts_with('+')).count();
    assert!(came > 0, "{then:?}");
}

#[test]
fn a_changed_value_is_told_with_the_former_one() {
    let log = Log::default();
    let value = state(1);
    let body = {
        let log = log.clone();
        move |value: i32| {
            let log = log.clone();
            Text::new("Text").on_change_of(value / 10, move |old, new| {
                log.note(alloc::format!("{old} {new}"))();
            })
        }
    };
    let mut pipeline = start(host(&value, body));
    log.expect(&[]);
    for (next, told) in [(2, None), (15, Some("0 1")), (30, Some("1 3"))] {
        value.set(next);
        frame(&mut pipeline);
        log.expect(told.as_slice());
    }
}

#[test]
fn each_description_in_one_update_counts() {
    let log = Log::default();
    let told = log.clone();
    let view = |value: i32| {
        let log = told.clone();
        Text::new("Text").on_change_of(value, move |old, new| {
            log.note(alloc::format!("{old} {new}"))();
        })
    };
    let mut element = view(1).create_element();
    element.update(&view(2));
    element.update(&view(2));
    element.update(&view(3));
    log.expect(&[]);
    assert!(crate::after_update::run_after_update());
    log.expect(&["1 2", "2 3"]);
}

#[test]
fn a_changed_value_does_not_draw_or_lay_out_again() {
    let view = |value: i32| Text::new("Text").on_change_of(value, |_, _| {});
    let mut element = view(1).create_element();
    let result = element.update(&view(2));
    assert!(matches!(result, crate::element::UpdateResult::NoChange));
    crate::after_update::run_after_update();
}

#[test]
fn states_set_by_each_of_the_three_are_shown() {
    let shown = state(String::from("start"));
    let step = state(0);
    let body = {
        let shown = shown.clone();
        move |step: i32| {
            let [come, go, change] = [(); 3].map(|()| shown.clone());
            VStack::new((
                Text::from_state(shown.clone()),
                (step < 2).then(|| {
                    Text::new("Part")
                        .on_appear(move || come.set("came".into()))
                        .on_disappear(move || go.set("went".into()))
                        .on_change_of(step, move |_, new| {
                            change.set(alloc::format!("step {new}"));
                        })
                }),
            ))
        }
    };
    let mut pipeline = start(host(&step, body));
    let expect = |pipeline: &mut RenderingPipeline, text: &str| {
        frame(pipeline);
        // What needs more than drawing comes with the next frame.
        frame(pipeline);
        let tree = pipeline.accessibility_tree();
        assert!(
            tree.nodes.iter().any(|node| node.properties.label == text),
            "{text}"
        );
        assert!(!pipeline.has_dirty());
    };
    expect(&mut pipeline, "came");
    step.set(1);
    expect(&mut pipeline, "step 1");
    step.set(2);
    expect(&mut pipeline, "went");
}

#[test]
fn a_new_root_sees_what_the_former_one_sets_as_it_goes() {
    let text = state(String::from("before"));
    let going = text.clone();
    let mut pipeline = start(Text::new("First").on_disappear(move || going.set("after".into())));
    let next = Window::new("Next", Text::from_state(text)).size(Size::new(200.0, 100.0));
    pipeline.set_root(next.create_element());
    pipeline.layout_initial();
    frame(&mut pipeline);
    let tree = pipeline.accessibility_tree();
    assert!(
        (tree.nodes.iter()).any(|node| node.properties.label == "after"),
        "{tree:?}"
    );
}

#[test]
fn a_window_that_closes_in_a_panic_does_not_call_the_application() {
    let log = Log::default();
    let pipeline = start(log.watch(Text::new("Text"), "text"));
    log.expect(&["+text"]);
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _pipeline = pipeline;
        std::panic::resume_unwind(Box::new(()));
    }));
    assert!(panic.is_err());
    log.expect(&[]);
    assert!(!crate::after_update::run_after_update());
}

#[test]
fn each_page_of_tabs_comes_and_goes_as_it_is_chosen() {
    let log = Log::default();
    let selected = state(0_usize);
    let page = |name: &'static str| {
        let log = log.clone();
        // Two pages of one type are the same view without a key.
        TabItem::new(name, move || log.watch(Text::new("Page"), name).key(name))
    };
    let tabs = TabView::with_selected_index(vec![page("one"), page("two")], selected.clone());
    let mut pipeline = start(tabs);
    log.expect(&["+one"]);
    selected.set(1);
    frame(&mut pipeline);
    frame(&mut pipeline);
    let mut told = log.0.take();
    told.sort();
    assert_eq!(told, ["+two", "-one"]);
}

#[test]
fn the_content_of_a_sheet_comes_and_goes_with_it() {
    let log = Log::default();
    let shown = state(false);
    let sheet = log.clone();
    let view = Text::new("Text").sheet(shown.clone(), move || {
        sheet.watch(Text::new("Sheet"), "sheet")
    });
    let mut pipeline = start(view);
    log.expect(&[]);
    shown.set(true);
    frame(&mut pipeline);
    log.expect(&["+sheet"]);
    shown.set(false);
    for _ in 0..40 {
        tick(&mut pipeline);
    }
    log.expect(&["-sheet"]);
}

#[test]
fn changed_values_are_told_before_what_appears_with_them() {
    let log = Log::default();
    let step = state(0);
    let body = {
        let log = log.clone();
        move |step: i32| {
            let [inner, outer] = ["inner", "outer"].map(|name| log.note(name));
            let new = (step > 0).then(|| log.watch(Text::new("New"), "new"));
            VStack::new((
                new,
                Text::new("Text").on_change_of(step, move |_, _| inner()),
            ))
            .on_change_of(step, move |_, _| outer())
        }
    };
    let mut pipeline = start(host(&step, body));
    step.set(1);
    frame(&mut pipeline);
    let mut told = log.0.take();
    assert_eq!(told.pop().as_deref(), Some("+new"));
    told.sort();
    assert_eq!(told, ["inner", "outer"]);
}

#[test]
fn a_state_set_as_a_view_appears_asks_for_the_next_frame() {
    let text = state(String::from("before"));
    let come = text.clone();
    let view = Text::from_state(text).on_appear(move || come.set("a longer text".into()));
    let mut pipeline = start(view);
    assert!(pipeline.has_dirty());
    frame(&mut pipeline);
    assert!(!pipeline.has_dirty());
    let tree = pipeline.accessibility_tree();
    assert!((tree.nodes.iter()).any(|node| node.properties.label == "a longer text"));
}

#[test]
fn what_the_content_depends_on_can_be_seen_from_outside() {
    let text = state(String::from("Text"));
    let view = Text::from_state(text);
    assert_eq!(view.listenables().len(), 1);
    let watched = (view.on_appear(|| {}).on_disappear(|| {})).on_change_of(1, |_, _| {});
    assert_eq!(watched.listenables().len(), 1);
}
