//! The examples of `docs/PREFERENCES.md` in a window.

use scarlet_ui::ComponentElement;
use scarlet_ui::pipeline::RenderingPipeline;
use scarlet_ui::prelude::*;
use std::any::Any;
use std::time::Duration;

const SIZE: Size = Size {
    width: 300.0,
    height: 100.0,
};

fn show(content: impl View + Clone) -> RenderingPipeline {
    let mut pipeline = RenderingPipeline::new();
    let window = Window::new("Test", content.alignment(Alignment::TopLeading));
    pipeline.set_root(window.decorated(false).size(SIZE).create_element());
    pipeline.resize(SIZE);
    pipeline.layout_initial();
    pipeline.render_for_present().unwrap();
    pipeline
}

/// The bounds of the only rectangle, as it is drawn.
fn marker(pipeline: &RenderingPipeline) -> Rect {
    fn find(element: &dyn Element, around: Point) -> Option<Rect> {
        let bounds = element.bounds();
        let mut origin = Point::new(around.x + bounds.left(), around.y + bounds.top());
        if element.children().is_empty() && element.type_name_debug().contains("Rectangle") {
            return Some(Rect::new(origin, bounds.size));
        }
        let object = element.render_object();
        if let Some(moved) = object.and_then(|object| object.subtree_transform()) {
            origin = moved.placed_at(origin).apply(origin);
        }
        let mut children = element.children().iter();
        children.find_map(|child| find(child.as_ref(), origin))
    }
    find(pipeline.element_tree().root().unwrap(), Point::ZERO).unwrap()
}

/// Where the chosen word is.
struct Chosen;

impl PreferenceKey for Chosen {
    type Value = Option<Rect>;

    fn default_value() -> Option<Rect> {
        None
    }

    fn reduce(chosen: &mut Option<Rect>, next: Option<Rect>) {
        *chosen = next.or(*chosen);
    }
}

#[derive(Clone)]
struct Words {
    chosen: State<usize>,
}

impl View for Words {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |words| {
            Box::new(words.content())
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.chosen]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl Words {
    fn content(&self) -> impl View + Clone + use<> {
        let chosen = self.chosen.get();
        // Blocks instead of words, as the fonts of machines differ.
        let words = [30.0, 50.0, 80.0].into_iter().enumerate();
        let words = words.map(|(index, width)| {
            Spacer::new()
                .frame(width, 20.0)
                .padding(8.0)
                .anchor_preference::<Chosen>(Anchor::bounds(), move |rect| {
                    (index == chosen).then_some(rect)
                })
        });
        HStack::new(words.collect::<Vec<_>>()).background_preference::<Chosen, _>(
            move |place, _| {
                let place = place.unwrap_or_default();
                Rectangle::new()
                    .corner_radius(8.0)
                    .frame(place.size.width, place.size.height)
                    .offset(place.left(), place.top())
                    .animation(Animation::linear(Duration::from_millis(200)), chosen)
            },
        )
    }
}

#[test]
fn a_marker_glides_to_the_chosen_word() {
    let chosen = State::new(StateId::new(9101), 1);
    let mut pipeline = show(Words {
        chosen: chosen.clone(),
    });
    assert_eq!(marker(&pipeline), Rect::from_xywh(46.0, 0.0, 66.0, 36.0));
    chosen.set(2);
    pipeline.render_for_present().unwrap();
    assert_eq!(marker(&pipeline), Rect::from_xywh(46.0, 0.0, 66.0, 36.0));
    pipeline.advance_visual_animations(Duration::from_millis(100));
    pipeline.render_for_present().unwrap();
    assert_eq!(marker(&pipeline), Rect::from_xywh(79.0, 0.0, 81.0, 36.0));
    pipeline.advance_visual_animations(Duration::from_millis(110));
    pipeline.render_for_present().unwrap();
    assert_eq!(marker(&pipeline), Rect::from_xywh(112.0, 0.0, 96.0, 36.0));
    assert!(!pipeline.has_dirty());
}

struct PageTitle;

impl PreferenceKey for PageTitle {
    type Value = String;

    fn default_value() -> String {
        String::from("Untitled")
    }

    fn reduce(title: &mut String, next: String) {
        *title = next;
    }
}

#[test]
fn a_page_gives_the_window_its_title() {
    let title = State::new(StateId::new(9102), String::new());
    let shown = title.clone();
    let page = Text::new("Dear reader").preference::<PageTitle>(String::from("Letter"));
    let window = VStack::new((Text::from_state(title.clone()), page))
        .on_preference_change::<PageTitle>(move |new| title.set(new.clone()));
    let _pipeline = show(window);
    assert_eq!(shown.get(), "Letter");
}
