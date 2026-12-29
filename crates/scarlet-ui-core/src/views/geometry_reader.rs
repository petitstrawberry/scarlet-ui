//! Content that depends on the room there is for it.

use alloc::boxed::Box;
use alloc::rc::Rc;
use core::any::Any;

use crate::element::{Element, ElementId, LayoutConstraints, UpdateResult};
use crate::environment::Values;
use crate::geometry::{EdgeInsets, Point, Rect, Size};
use crate::pipeline::MountContext;
use crate::view::View;

/// Takes the room it is offered and builds its content for that size.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let view = GeometryReader::new(|size| {
///     if size.width < 600.0 {
///         Either::First(Text::new("Narrow"))
///     } else {
///         Either::Second(Text::new("With room for more"))
///     }
/// });
/// ```
///
/// The content starts at the top left and is built again when the size changes,
/// within the same layout. In a direction without a limit, such as down a
/// [`ScrollView`](crate::ScrollView), the size given to the content is zero and
/// the reader is as large as the content.
///
/// To only take note of the size of a view, use
/// [`on_geometry_change`](crate::view::ViewExt::on_geometry_change).
#[derive(Clone)]
pub struct GeometryReader {
    content: Rc<dyn Fn(Size) -> Box<dyn View>>,
}

impl GeometryReader {
    pub fn new<V: View>(content: impl Fn(Size) -> V + 'static) -> Self {
        Self {
            content: Rc::new(move |size| Box::new(content(size))),
        }
    }
}

impl View for GeometryReader {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(GeometryReaderElement {
            id: ElementId::generate(),
            view: self.clone(),
            child: None,
            built_for: None,
            position: Point::ZERO,
            size: Size::ZERO,
            last_constraints: None,
            mount_context: None,
            environment: crate::environment::current(),
            safe_area_insets: EdgeInsets::ZERO,
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct GeometryReaderElement {
    id: ElementId,
    view: GeometryReader,
    child: Option<Box<dyn Element>>,
    /// The size that the child was built for, unless it is out of date.
    built_for: Option<Size>,
    position: Point,
    size: Size,
    last_constraints: Option<LayoutConstraints>,
    mount_context: Option<MountContext>,
    /// What surrounds the content, which is built during layout.
    environment: Values,
    safe_area_insets: EdgeInsets,
}

impl GeometryReaderElement {
    fn build(&mut self, size: Size) {
        if self.built_for == Some(size) {
            return;
        }
        let _environment = self.environment.enter();
        let view = (self.view.content)(size);
        crate::element::update_child(&mut self.child, Some(view.as_ref()), self.mount_context);
        self.built_for = Some(size);
    }
}

impl Element for GeometryReaderElement {
    fn id(&self) -> ElementId {
        self.id
    }

    fn type_name(&self) -> &str {
        "GeometryReader"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn children(&self) -> &[Box<dyn Element>] {
        self.child.as_slice()
    }

    fn children_mut(&mut self) -> &mut [Box<dyn Element>] {
        self.child.as_mut_slice()
    }

    fn update(&mut self, new_view: &dyn View) -> UpdateResult {
        let Some(new_view) = new_view.as_any().downcast_ref::<GeometryReader>() else {
            return UpdateResult::Replaced;
        };
        self.view = new_view.clone();
        self.environment = crate::environment::current();
        // What the content shows can have changed, which only it knows.
        self.built_for = None;
        UpdateResult::Updated
    }

    fn rebuild(&mut self) -> UpdateResult {
        UpdateResult::NoChange
    }

    fn mount(&mut self, ctx: &MountContext) {
        self.mount_context = Some(*ctx);
        if let Some(child) = &mut self.child {
            child.mount(ctx);
        }
    }

    fn unmount(&mut self) {
        if let Some(child) = &mut self.child {
            child.unmount();
        }
        self.mount_context = None;
    }

    fn set_safe_area_insets(&mut self, insets: EdgeInsets) {
        self.safe_area_insets = insets;
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.last_constraints = Some(constraints);
        let room = |min: f32, max: f32| if max.is_finite() { max.max(min) } else { min };
        let size = Size::new(
            room(constraints.min_width, constraints.max_width),
            room(constraints.min_height, constraints.max_height),
        );
        self.build(size);
        let mut content = Size::ZERO;
        if let Some(child) = &mut self.child {
            let or_unlimited = |size: f32, max: f32| if max.is_finite() { size } else { max };
            child.set_safe_area_insets(self.safe_area_insets);
            child.begin_layout();
            content = child.layout(LayoutConstraints::loose(
                or_unlimited(size.width, constraints.max_width),
                or_unlimited(size.height, constraints.max_height),
            ));
            child.set_position(Point::ZERO);
        }
        let extent = |size: f32, max: f32, content: f32| {
            if max.is_finite() {
                size
            } else {
                content.max(size)
            }
        };
        self.size = Size::new(
            extent(size.width, constraints.max_width, content.width),
            extent(size.height, constraints.max_height, content.height),
        );
        self.size
    }

    fn last_layout_constraints(&self) -> Option<LayoutConstraints> {
        self.last_constraints
    }

    fn set_last_layout_constraints(&mut self, constraints: LayoutConstraints) {
        self.last_constraints = Some(constraints);
    }

    fn position(&self) -> Point {
        self.position
    }

    fn set_position(&mut self, position: Point) {
        self.position = position;
    }

    fn set_viewport_hint(&mut self, viewport: Rect) -> bool {
        (self.child.as_mut()).is_some_and(|child| child.set_viewport_hint(viewport))
    }

    fn bounds(&self) -> Rect {
        Rect::new(self.position, self.size)
    }

    // Only the content takes input.
    fn hit_test(&self, _point: Point) -> bool {
        false
    }

    fn fill_width(&self) -> bool {
        true
    }

    fn fill_height(&self) -> bool {
        true
    }

    fn clear_buffers(&mut self) {
        if let Some(child) = &mut self.child {
            child.clear_buffers();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{State, generate_state_id};
    use crate::view::ViewExt;
    use crate::views::rebuilt::Rebuilt;
    use crate::views::{HStack, Rectangle, Text, Window};
    use alloc::format;
    use alloc::string::String;
    use alloc::vec::Vec;

    fn labels(pipeline: &crate::pipeline::RenderingPipeline) -> Vec<String> {
        let nodes = pipeline.accessibility_tree().nodes;
        let labels = nodes.into_iter().map(|node| node.properties.label);
        labels.filter(|label| label.contains('x')).collect()
    }

    fn reader(name: &'static str) -> GeometryReader {
        GeometryReader::new(move |size| Text::new(format!("{name}{}x{}", size.width, size.height)))
    }

    fn pipeline(content: impl View + Clone) -> crate::pipeline::RenderingPipeline {
        let mut pipeline = crate::pipeline::RenderingPipeline::new();
        let window = Window::new("Test", content).decorated(false);
        pipeline.set_root(window.size(Size::new(300.0, 200.0)).create_element());
        pipeline.layout_initial();
        pipeline.render_for_present().unwrap();
        pipeline
    }

    #[test]
    fn the_content_is_built_for_the_room_that_is_left() {
        let left = Rectangle::new().frame(100.0, 50.0);
        let pipeline = pipeline(HStack::new((left, reader("at "))));
        assert_eq!(labels(&pipeline), ["at 200x200"]);
    }

    #[test]
    fn it_follows_changes_of_its_size_and_of_what_is_around() {
        let width = state(300.0_f32);
        let name = state("a ");
        let inner = name.clone();
        let content = Rebuilt::new(width.clone(), move |width| {
            Rebuilt::new(inner.clone(), reader).frame(width, 200.0)
        });
        let mut pipeline = pipeline(content);
        assert_eq!(labels(&pipeline), ["a 300x200"]);
        width.set(120.0);
        pipeline.render_for_present().unwrap();
        assert_eq!(labels(&pipeline), ["a 120x200"]);
        name.set("b ");
        pipeline.render_for_present().unwrap();
        assert_eq!(labels(&pipeline), ["b 120x200"]);
    }

    #[test]
    fn states_inside_survive_a_change_of_size() {
        let (width, clicks) = (state(300.0_f32), state(0));
        let shown = clicks.clone();
        let content = Rebuilt::new(width.clone(), move |width| {
            let clicks = shown.clone();
            GeometryReader::new(move |_| {
                Rebuilt::new(clicks.clone(), |count| Text::new(format!("{count}x")))
            })
            .frame(width, 100.0)
        });
        let mut pipeline = pipeline(content);
        clicks.set(1);
        pipeline.render_for_present().unwrap();
        assert_eq!(labels(&pipeline), ["1x"]);
        width.set(100.0);
        clicks.set(2);
        pipeline.render_for_present().unwrap();
        assert_eq!(labels(&pipeline), ["2x"]);
    }

    #[test]
    fn without_a_limit_it_is_as_large_as_its_content() {
        let seen = state(Size::new(1.0, 1.0));
        let shown = seen.clone();
        let reader = GeometryReader::new(move |size| {
            shown.set(size);
            Rectangle::new().frame(size.width / 2.0, 70.0)
        });
        let mut element = reader.create_element();
        let size = element.layout(LayoutConstraints::new(0.0, 200.0, 0.0, f32::INFINITY));
        assert_eq!(seen.get(), Size::new(200.0, 0.0));
        assert_eq!(size, Size::new(200.0, 70.0));
    }

    fn state<T: Clone + 'static>(value: T) -> State<T> {
        State::new(generate_state_id(), value)
    }
}
