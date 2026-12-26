use super::*;
use crate::pipeline::RenderingPipeline;
use crate::view::{View, ViewExt};
use crate::views::{Select, Slider, TextField, Toggle, VStack};
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::AtomicUsize;

#[derive(Clone, Debug, PartialEq)]
struct Task {
    id: u32,
    title: String,
    done: bool,
}

fn state<T>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

fn task(id: u32) -> Task {
    Task {
        id,
        title: alloc::format!("Task {id}"),
        done: false,
    }
}

fn count(listenable: &dyn Listenable) -> (Arc<AtomicUsize>, SubscriptionId) {
    let count = Arc::new(AtomicUsize::new(0));
    let id = listenable.subscribe_any({
        let count = count.clone();
        Arc::new(move || {
            count.fetch_add(1, Ordering::Relaxed);
        })
    });
    (count, id)
}

fn taken(count: &AtomicUsize) -> usize {
    count.swap(0, Ordering::Relaxed)
}

#[test]
fn a_part_reads_and_writes_the_state_it_is_in() {
    let task = state(task(1));
    let title = task.bind(|task| &mut task.title);
    title.update(|title| title.push('!'));
    assert_eq!(task.get().title, "Task 1!");
    task.update(|task| task.title = "Other".into());
    assert_eq!(title.get(), "Other");
}

#[test]
fn a_part_is_notified_only_when_it_changes_and_its_owner_always() {
    let task = state(task(1));
    let done = task.bind(|task| &mut task.done);
    let (whole, _) = count(&task);
    let (part, id) = count(&done);

    task.update(|task| task.title.clear());
    assert_eq!((taken(&whole), taken(&part)), (1, 0));
    done.set(true);
    assert_eq!((taken(&whole), taken(&part)), (1, 1));
    done.set(true);
    assert_eq!((taken(&whole), taken(&part)), (1, 0));
    done.set(false);
    assert_eq!((taken(&whole), taken(&part)), (1, 1));

    // Any handle on the same part can end the subscription.
    assert!(task.bind(|task| &mut task.done).unsubscribe(id));
    done.set(true);
    assert_eq!((taken(&whole), taken(&part)), (1, 0));
}

#[test]
fn bindings_nest_and_convert() {
    let nested = state((task(1), 0.25_f32));
    let title = nested
        .bind(|value| &mut value.0)
        .bind(|task| &mut task.title);
    let percent = nested.bind(|value| &mut value.1).bind_map(
        |part| libm::roundf(part * 100.0) as u32,
        |part, percent| *part = percent as f32 / 100.0,
    );
    let (titles, _) = count(&title);
    let (percents, _) = count(&percent);
    assert_eq!(percent.get(), 25);
    percent.update(|percent| *percent += 50);
    assert_eq!(nested.get().1, 0.75);
    assert_eq!((taken(&titles), taken(&percents)), (0, 1));
    // Not a different percentage.
    nested.update(|value| value.1 = 0.751);
    assert_eq!((taken(&titles), taken(&percents)), (0, 0));
    title.set("Nested".into());
    assert_eq!(nested.get().0.title, "Nested");
    assert_eq!((taken(&titles), taken(&percents)), (1, 0));
}

#[test]
fn an_item_is_followed_through_the_list_and_ignored_once_gone() {
    let tasks = state((0..4).map(task).collect::<Vec<_>>());
    assert!(tasks.bind_item(|task| task.id == 9).is_none());
    let item = tasks.bind_item(|task| task.id == 2).unwrap();
    let done = item.bind(|task| &mut task.done);
    let (changes, _) = count(&item);

    tasks.update(|tasks| tasks.reverse());
    tasks.update(|tasks| tasks.insert(0, task(7)));
    assert_eq!(taken(&changes), 0);
    done.set(true);
    assert_eq!(taken(&changes), 1);
    assert!(tasks.get().iter().all(|task| task.done == (task.id == 2)));

    tasks.update(|tasks| tasks.retain(|task| task.id != 2));
    let rest = tasks.get();
    let (whole, _) = count(&tasks);
    done.set(false);
    item.set(task(0));
    assert_eq!(item.get().id, 2, "still readable by what is on its way out");
    assert_eq!(tasks.get(), rest);
    assert_eq!(taken(&whole), 0, "nothing was written");
}

#[test]
fn every_item_gets_a_binding_of_its_own() {
    let tasks = state((0..3).map(task).collect::<Vec<_>>());
    let items = tasks.bind_items(|task| task.id);
    let counts: Vec<_> = items.iter().map(|item| count(item).0).collect();
    items[1].update(|task| task.done = true);
    assert!(tasks.get()[1].done);
    assert_eq!(
        counts.iter().map(|count| taken(count)).collect::<Vec<_>>(),
        [0, 1, 0]
    );
}

#[test]
fn a_constant_ignores_changes() {
    let constant = Binding::constant(3);
    let (changes, id) = count(&constant);
    constant.set(4);
    constant.update(|value| *value += 1);
    assert_eq!((constant.get(), taken(&changes)), (3, 0));
    assert!(!constant.unsubscribe(id));
}

#[test]
fn a_subscription_does_not_keep_the_state_alive() {
    struct Dropped(Arc<AtomicUsize>);
    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
    let drops = Arc::new(AtomicUsize::new(0));
    let state = state((Dropped(drops.clone()), 1));
    let part = state.bind(|value| &mut value.1);
    let _ = count(&part.bind_map(|value| *value, |value, new| *value = new));
    drop((state, part));
    assert_eq!(taken(&drops), 1);
}

#[test]
fn a_binding_can_be_used_on_another_thread() {
    fn assert_send_sync<T: Send + Sync>(_: &T) {}
    let state = state((1, 2));
    let part = state.bind(|value| &mut value.1);
    assert_send_sync(&part);
    std::thread::spawn(move || part.set(3)).join().unwrap();
    assert_eq!(state.get(), (1, 3));
}

#[derive(Clone)]
struct Form {
    on: bool,
    volume: f32,
    name: String,
    choice: usize,
}

fn form() -> State<Form> {
    state(Form {
        on: false,
        volume: 0.5,
        name: "Name".into(),
        choice: 0,
    })
}

/// Counts how often it describes its controls again.
#[derive(Clone)]
struct FormView {
    form: State<Form>,
    builds: Arc<AtomicUsize>,
    title: Binding<String>,
}

impl View for FormView {
    fn create_element(&self) -> alloc::boxed::Box<dyn crate::element::Element> {
        alloc::boxed::Box::new(crate::element::ComponentElement::new_with_builder(
            self.clone(),
            |view| {
                view.builds.fetch_add(1, Ordering::Relaxed);
                let form = &view.form;
                alloc::boxed::Box::new(VStack::new((
                    Toggle::new(form.bind(|form| &mut form.on)),
                    Slider::new(form.bind(|form| &mut form.volume)).frame(200.0, 24.0),
                    TextField::new(form.bind(|form| &mut form.name)),
                    Select::new(
                        alloc::vec!["A".into(), "B".into()],
                        form.bind(|form| &mut form.choice),
                    ),
                )))
            },
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.title]
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

fn find<R>(
    element: &dyn crate::element::Element,
    read: &dyn Fn(&dyn core::any::Any) -> Option<R>,
) -> Option<R> {
    element
        .render_object()
        .and_then(|object| read(object.as_any()))
        .or_else(|| {
            element
                .children()
                .iter()
                .find_map(|child| find(child.as_ref(), read))
        })
}

#[test]
fn controls_follow_and_edit_a_part_across_rebuilds() {
    use crate::views::{SelectRenderObject, SliderRenderObject, ToggleRenderObject};

    let form = form();
    let title = state(String::new());
    let builds = Arc::new(AtomicUsize::new(0));
    let mut pipeline = RenderingPipeline::new();
    let view = FormView {
        form: form.clone(),
        builds: builds.clone(),
        title: title.clone().into(),
    };
    pipeline.set_root(
        crate::views::Window::new("Test", view)
            .decorated(false)
            .size(crate::geometry::Size::new(400.0, 300.0))
            .create_element(),
    );
    pipeline.layout_initial();
    pipeline.render_for_present().unwrap();
    assert_eq!(taken(&builds), 1);
    let read = |pipeline: &mut RenderingPipeline| {
        let root = pipeline.element_tree().root().unwrap();
        (
            find(root, &|object| {
                object
                    .downcast_ref::<ToggleRenderObject>()
                    .map(|toggle| toggle.get_is_on())
            })
            .unwrap(),
            find(root, &|object| {
                object
                    .downcast_ref::<SliderRenderObject>()
                    .map(|slider| slider.get_value())
            })
            .unwrap(),
            find(root, &|object| {
                object
                    .downcast_ref::<SelectRenderObject>()
                    .map(|select| select.is_expanded())
            })
            .unwrap(),
        )
    };
    form.update(|form| {
        form.on = true;
        form.volume = 0.75;
    });
    pipeline.render_for_present().unwrap();
    assert_eq!(read(&mut pipeline), (true, 0.75, false));
    assert_eq!(taken(&builds), 0, "only the controls depend on the form");

    // Open the list, then describe everything again with new bindings.
    let select = |pipeline: &mut RenderingPipeline, x: i32, y: i32| {
        for event in [
            crate::event::MouseEvent::ButtonPressed {
                button: crate::event::MouseButton::Left,
                x,
                y,
                click_count: 1,
            },
            crate::event::MouseEvent::ButtonReleased {
                button: crate::event::MouseButton::Left,
                x,
                y,
                click_count: 1,
            },
        ] {
            pipeline.handle_event(&crate::event::Event::Mouse(event));
        }
        pipeline.render_for_present().unwrap();
    };
    let root = pipeline.element_tree().root().unwrap();
    let bounds = select_bounds(root, crate::geometry::Point::ZERO).unwrap();
    let center = bounds.center();
    select(&mut pipeline, center.x as i32, center.y as i32);
    assert!(read(&mut pipeline).2, "opened");
    title.set("Changed".into());
    pipeline.render_for_present().unwrap();
    assert_eq!(taken(&builds), 1);
    assert!(read(&mut pipeline).2, "a new description keeps it open");
}

fn select_bounds(
    element: &dyn crate::element::Element,
    origin: crate::geometry::Point,
) -> Option<crate::geometry::Rect> {
    let bounds = element.bounds();
    let origin =
        crate::geometry::Point::new(origin.x + bounds.origin.x, origin.y + bounds.origin.y);
    if element
        .render_object()
        .is_some_and(|object| object.as_any().is::<crate::views::SelectRenderObject>())
    {
        return Some(crate::geometry::Rect::new(origin, bounds.size));
    }
    element
        .children()
        .iter()
        .find_map(|child| select_bounds(child.as_ref(), origin))
}
