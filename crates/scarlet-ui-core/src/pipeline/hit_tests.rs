//! Passing over what a point cannot hit has to find the same as looking at
//! every element.
use super::*;
use crate::element::{ComponentElement, ElementId, is_hit, point_for_children};
use crate::geometry::{EdgeInsets, Point, Size};
use crate::state::{State, generate_state_id};
use crate::view::{View, ViewExt};
use crate::views::{HStack, Rectangle, ScrollView, Text, VStack, Window};

const SIZE: Size = Size {
    width: 240.0,
    height: 240.0,
};

/// Looks at everything that is not clipped.
fn slow(element: &dyn Element, point: Point) -> Option<Vec<ElementId>> {
    if element.is_leaving() {
        return None;
    }
    if let Some(object) = element.render_object() {
        let clip = object.clip_bounds(element.position());
        let position = element.position();
        let local = Point::new(point.x - position.x, point.y - position.y);
        if !object.allows_hit_testing()
            || !object.accepts_point(local)
            || clip.is_some_and(|(clip, _)| !clip.contains(point))
        {
            return None;
        }
    }
    let inside = point_for_children(element, point);
    let mut path = (element.children().iter().rev())
        .find_map(|child| slow(child.as_ref(), inside))
        .or_else(|| is_hit(element, point).then(Vec::new))?;
    path.insert(0, element.id());
    Some(path)
}

fn compare(pipeline: &RenderingPipeline) -> usize {
    let tree = pipeline.element_tree();
    let dispatcher = crate::event::EventDispatcher::new();
    let mut found = alloc::collections::BTreeSet::new();
    for y in (-20..260).step_by(3) {
        for x in (-20..260).step_by(3) {
            let point = Point::new(x as f32, y as f32);
            let path = dispatcher.hit_test_with_path_ids(tree, point);
            assert_eq!(path, slow(tree.root().unwrap(), point), "{point:?}");
            found.extend(path.and_then(|path| path.last().copied()));
        }
    }
    found.len()
}

#[derive(Clone)]
struct Page(State<f32>);

impl View for Page {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |page| {
            let block = || Rectangle::new().frame(40.0, 20.0);
            // Out of its frame, moved away, turned, and on click.
            let rows = (
                HStack::new((block(), block().padding(4.0), Text::new("text"))),
                Rectangle::new().frame(60.0, 50.0).frame(30.0, page.0.get()),
                block().offset(50.0, 30.0),
                block().rotation_effect(30.0),
                block()
                    .on_click(|| {})
                    .padding_insets(EdgeInsets::new(9.0, 2.0, 0.0, 5.0)),
                ScrollView::new(VStack::new((block(), block(), block()))).frame(60.0, 30.0),
            );
            Box::new(VStack::new(rows))
        }))
    }
    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        alloc::vec![&self.0]
    }
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

#[test]
fn what_is_passed_over_could_not_be_hit() {
    let height = State::new(generate_state_id(), 10.0);
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_paint_enabled(false);
    pipeline.set_root(
        Window::new("Test", Page(height.clone()))
            .decorated(false)
            .size(SIZE)
            .create_element(),
    );
    pipeline.resize(SIZE);
    pipeline.layout_initial();
    pipeline.render();
    assert!(compare(&pipeline) > 8);
    // Everything below moves.
    for next in [45.0, 0.0, 25.0] {
        height.set(next);
        pipeline.render();
        assert!(compare(&pipeline) > 8);
    }
}

#[test]
fn many_rows_and_columns_are_hit_where_they_are() {
    let height = State::new(generate_state_id(), 3.0);
    #[derive(Clone)]
    struct Many(State<f32>, bool);
    impl View for Many {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(ComponentElement::new_with_builder(self.clone(), |many| {
                let high = many.0.get();
                let block = |at: usize| {
                    let high = high + (at % 5) as f32;
                    let click = Rectangle::new().frame(4.0, 4.0).on_click(|| {});
                    click.padding_insets(EdgeInsets::new(high, 1.0, 0.0, 3.0))
                };
                let blocks = (0..40).map(block).collect::<Vec<_>>();
                if many.1 {
                    Box::new(HStack::new(blocks).spacing(1.0))
                } else {
                    // Rows that lie over each other are in no order.
                    Box::new(VStack::new(blocks).spacing(high - 5.0))
                }
            }))
        }
        fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
            alloc::vec![&self.0]
        }
        fn as_any(&self) -> &dyn core::any::Any {
            self
        }
    }
    fn check_near(element: &dyn Element) {
        for at in (-10..300).step_by(7) {
            let area = Rect::from_xywh(at as f32, at as f32, 20.0, 20.0);
            let near = element.children_near(area);
            for (index, child) in element.children().iter().enumerate() {
                let bounds = child.bounds();
                let apart = bounds.right() < area.left()
                    || bounds.left() > area.right()
                    || bounds.bottom() < area.top()
                    || bounds.top() > area.bottom();
                assert!(near.contains(&index) || apart);
            }
        }
        element
            .children()
            .iter()
            .for_each(|child| check_near(child.as_ref()));
    }
    for beside in [false, true] {
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_paint_enabled(false);
        pipeline.set_root(
            Window::new("Test", Many(height.clone(), beside))
                .decorated(false)
                .size(SIZE)
                .create_element(),
        );
        pipeline.resize(SIZE);
        pipeline.layout_initial();
        for next in [3.0, 9.0, 0.0, 6.0] {
            height.set(next);
            pipeline.render();
            assert!(compare(&pipeline) > 8);
            check_near(pipeline.element_tree().root().unwrap());
        }
    }
}

#[test]
fn looking_for_what_encloses_an_element_keeps_its_place() {
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_paint_enabled(false);
    let height = State::new(generate_state_id(), 10.0);
    pipeline.set_root(Window::new("Test", Page(height)).create_element());
    pipeline.layout_initial();
    let tree = pipeline.element_tree_mut();
    let mut ids = Vec::new();
    fn walk(element: &dyn Element, ids: &mut Vec<ElementId>) {
        ids.push(element.id());
        for child in element.children() {
            walk(child.as_ref(), ids);
        }
    }
    walk(tree.root().unwrap(), &mut ids);
    for &first in &ids {
        for &second in &ids {
            for id in [first, second, first] {
                assert_eq!(tree.find_element(id).unwrap().id(), id);
                assert_eq!(tree.find_event_target(id).unwrap().id(), id);
                assert_eq!(tree.find_path_ids(id).unwrap().last(), Some(&id));
            }
        }
    }
    assert!(tree.find_element(ElementId::new(u64::MAX as _)).is_none());
}
