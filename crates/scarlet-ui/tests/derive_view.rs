//! The public View derive must build its content rather than recursively wrap itself.

use std::sync::atomic::{AtomicUsize, Ordering};

use scarlet_ui::event::Phase;
use scarlet_ui::backend::objects::SliderRenderObject;
use scarlet_ui::{ComponentElement, prelude::*};

static CLONE_COUNT: AtomicUsize = AtomicUsize::new(0);
static CONTENT_COUNT: AtomicUsize = AtomicUsize::new(0);

#[derive(View, Default)]
#[view(body = build_counter)]
struct Counter {
    count: State<i32>,
}

impl Clone for Counter {
    fn clone(&self) -> Self {
        // Bound the old recursion so a regression fails without a stack overflow.
        let clone_count = CLONE_COUNT.fetch_add(1, Ordering::SeqCst);
        if clone_count >= 4 {
            eprintln!("derived View recursively creates itself instead of its content");
        }
        assert!(
            clone_count < 4,
            "derived View recursively creates itself instead of its content"
        );
        Self {
            count: self.count.clone(),
        }
    }
}

impl Counter {
    fn build_counter(&self) -> impl View + Clone + 'static {
        CONTENT_COUNT.fetch_add(1, Ordering::SeqCst);
        Text::new(format!("Counter: {}", self.count.get()))
    }
}

#[test]
fn derived_view_builds_content_and_retains_state() {
    CLONE_COUNT.store(0, Ordering::SeqCst);
    CONTENT_COUNT.store(0, Ordering::SeqCst);
    let counter = Counter::default();
    assert_eq!(counter.count.get(), 0);
    assert_eq!(counter.listenables().len(), 1);

    let mut element = counter.create_element();
    assert_eq!(CONTENT_COUNT.load(Ordering::SeqCst), 1);
    assert_eq!(CLONE_COUNT.load(Ordering::SeqCst), 1);
    let component = element
        .as_any()
        .downcast_ref::<ComponentElement<Counter>>()
        .expect("the derive should create a ComponentElement");

    counter.count.set(7);
    assert_eq!(component.view().count.get(), 7);
    let child_id = element.children()[0].id();
    element.rebuild();
    assert_eq!(CONTENT_COUNT.load(Ordering::SeqCst), 2);
    assert_eq!(CLONE_COUNT.load(Ordering::SeqCst), 1);
    assert_eq!(element.children()[0].id(), child_id);
}

#[derive(ApplicationState, Clone, Default)]
struct SceneApp {
    count: State<i32>,
    label: State<String>,
    #[application(untracked)]
    hidden: State<bool>,
}

impl Application for SceneApp {
    fn scenes(&self) -> impl Scene {
        WindowGroup::new(
            "main",
            Window::new("Scene app", Text::new(self.label.get())),
        )
    }
}

#[test]
fn an_application_is_not_a_view() {
    let app = SceneApp::default();
    assert_ne!(app.count.id(), app.label.id());
    // Not what is marked as untracked.
    assert_eq!(app.states().len(), 2);
    assert!(!app.hidden.get());
    let mut builder = SceneBuilder::new();
    app.scenes().build(&mut builder);
    let declarations = builder.into_declarations();
    assert_eq!(declarations.len(), 1);
    assert_eq!(declarations[0].key.as_str(), "main");
    let _element = declarations[0].view.create_element();
}

/// A view that has windows as well needs no second derive.
#[derive(View, Clone, Default)]
struct Both {
    count: State<i32>,
}

impl Both {
    fn body(&self) -> impl View + Clone + 'static {
        Text::new(self.count.get().to_string())
    }
}

impl Application for Both {
    fn scenes(&self) -> impl Scene {
        WindowGroup::new("main", Window::new("Both", self.clone()))
    }
}

#[test]
fn a_view_can_be_the_application() {
    let app = Both::default();
    assert_eq!(app.states().len(), 1);
    let mut builder = SceneBuilder::new();
    app.scenes().build(&mut builder);
    let _element = builder.into_declarations()[0].view.create_element();
}

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Name,
    Password,
}

/// The form of `docs/FOCUS.md`, which needs no value but its states.
#[derive(View, Clone, Default)]
struct SignIn {
    name: State<String>,
    focus: FocusState<Field>,
    #[view(untracked)]
    hidden: scarlet_ui::state::FocusState<Field>,
}

impl SignIn {
    fn body(&self) -> impl View + Clone + 'static {
        TextField::new(self.name.clone())
            .focused(self.focus.on(Field::Name))
            .focused(self.hidden.on(Field::Password))
    }
}

#[test]
fn a_focus_state_is_a_state_of_the_component() {
    let form = SignIn::default();
    assert_ne!(form.focus, form.hidden);
    assert_ne!(form.focus.id(), form.hidden.id());
    assert_eq!(form.focus, form.clone().focus);
    // The name and the focus, but not what is marked as untracked.
    assert_eq!(form.listenables().len(), 2);
    let _element = form.create_element();
}

#[derive(Clone, Default)]
struct Volume {
    level: State<f32>,
}

#[derive(Clone, Default)]
struct Brightness {
    level: State<f32>,
}

#[test]
fn every_default_has_states_with_ids_of_their_own() {
    let (volume, second, brightness) =
        (Volume::default(), Volume::default(), Brightness::default());
    assert_ne!(volume.level.id(), second.level.id());
    assert_ne!(volume.level.id(), brightness.level.id());
    assert_eq!(volume.level.id(), volume.clone().level.id());
}

#[test]
fn dragging_the_slider_of_one_component_leaves_another_alone() {
    let (volume, brightness) = (Volume::default(), Brightness::default());
    let mut dragged = Slider::new(volume.level.clone()).create_element();
    let mut idle = Slider::new(brightness.level.clone()).create_element();
    for element in [&mut dragged, &mut idle] {
        element.layout(LayoutConstraints::tight(200.0, 20.0));
    }
    dragged.handle_event(
        &Event::Mouse(MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x: 150.0,
            y: 10.0,
            click_count: 1,
        }),
        Phase::Target,
    );
    dragged.update(&Slider::new(volume.level.clone()));
    idle.update(&Slider::new(brightness.level.clone()));
    let is_dragging = |element: &dyn Element| {
        let object = element.render_object().unwrap().as_any();
        let slider = object.downcast_ref::<SliderRenderObject>().unwrap();
        slider.is_dragging()
    };
    assert!(is_dragging(dragged.as_ref()));
    assert!(!is_dragging(idle.as_ref()));
    assert!(volume.level.get() > 0.7);
    assert_eq!(brightness.level.get(), 0.0);
}

/// Code that names the derives and the macros keeps compiling beside the prelude.
mod imported_by_name {
    use scarlet_ui::{View, prelude::*, vstack};
    use scarlet_ui_macros::View;

    #[derive(View, Clone)]
    #[view(body = content)]
    pub struct Greeting;

    impl Greeting {
        fn content(&self) -> impl View + Clone + 'static {
            vstack! { Text::new("Hello") }
        }
    }
}

#[test]
fn the_derive_can_be_imported_by_name() {
    assert_eq!(imported_by_name::Greeting.create_element().children().len(), 1);
}
