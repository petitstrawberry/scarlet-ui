//! The size of scrolled content that was given no size.
use super::*;
use crate::pipeline::RenderingPipeline;
use crate::state::StateId;
use crate::view::ViewExt;
use crate::views::{HStack, LazyVStack, Rectangle, Spacer, Text, VStack, ZStack};
use crate::{hstack, vstack};

const VIEW: (f32, f32) = (200.0, 100.0);

fn shown(view: impl View + Clone + 'static) -> RenderingPipeline {
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_root(view.frame(VIEW.0, VIEW.1).create_element());
    pipeline.layout_initial();
    pipeline
}

fn find<'a, T: 'static>(element: &'a dyn Element) -> Option<&'a dyn Element> {
    if element
        .render_object()
        .is_some_and(|o| o.as_any().is::<T>())
    {
        return Some(element);
    }
    element
        .children()
        .iter()
        .find_map(|child| find::<T>(child.as_ref()))
}

/// The scrolled content: its size and the bounds of what is in it.
fn content<V: View + Clone + 'static>(pipeline: &RenderingPipeline) -> (Size, Vec<Rect>) {
    let root = pipeline.element_tree().root().unwrap();
    let scroll = find::<ScrollViewRenderObject<V>>(root).expect("a scroll view");
    let object = scroll.render_object().unwrap();
    let size = object
        .as_any()
        .downcast_ref::<ScrollViewRenderObject<V>>()
        .unwrap()
        .content_size();
    // Wrappers of one child are not of interest.
    let mut element = scroll.children()[0].as_ref();
    while element.children().len() == 1 {
        element = element.children()[0].as_ref();
    }
    (
        size,
        element
            .children()
            .iter()
            .map(|child| child.bounds())
            .collect(),
    )
}

fn check<V: View + Clone + 'static>(view: V, axes: ScrollAxis) -> (Size, Vec<Rect>) {
    content::<V>(&shown(ScrollView::new(view).axes(axes)))
}

fn block(width: f32, height: f32) -> impl View + Clone + 'static {
    Rectangle::new().frame(width, height)
}

#[test]
fn a_stack_higher_than_the_viewport_scrolls_to_its_end() {
    let view = vstack![block(50.0, 80.0), block(50.0, 80.0), block(50.0, 80.0)].spacing(10.0);
    let (size, bounds) = check(view, ScrollAxis::Vertical);
    assert_eq!(size, Size::new(200.0, 260.0));
    assert_eq!(bounds[2], Rect::from_xywh(75.0, 180.0, 50.0, 80.0));
}

#[test]
fn modifiers_around_the_stack_keep_its_height() {
    let view = vstack![block(50.0, 80.0), block(50.0, 80.0)]
        .spacing(0.0)
        .padding(10.0)
        .background(Color::rgb(1, 2, 3));
    assert_eq!(check(view, ScrollAxis::Vertical).0, Size::new(200.0, 180.0));
}

#[test]
fn a_long_text_scrolls() {
    let (size, _) = check(
        Text::new("many words in here ".repeat(60)).line_limit(None),
        ScrollAxis::Vertical,
    );
    assert_eq!(size.width, 200.0);
    assert!(size.height > 300.0 && size.height.is_finite(), "{size:?}");
}

#[test]
fn a_spacer_still_pushes_down_to_the_edge_while_everything_fits() {
    let view = vstack![block(50.0, 20.0), Spacer::new(), block(50.0, 20.0)].spacing(0.0);
    let (size, bounds) = check(view, ScrollAxis::Vertical);
    assert_eq!(size.height, 100.0);
    assert_eq!(bounds[2].origin.y, 80.0);

    let view = vstack![block(50.0, 90.0), Spacer::new(), block(50.0, 90.0)].spacing(0.0);
    let (size, bounds) = check(view, ScrollAxis::Vertical);
    assert_eq!(size.height, 180.0);
    assert_eq!(bounds[2].origin.y, 90.0);
}

#[test]
fn a_list_among_other_views_still_takes_the_rest_of_the_viewport() {
    let list = ScrollView::new(LazyVStack::new(100, 20.0, |_| Spacer::new()));
    let (size, bounds) = check(
        vstack![block(50.0, 30.0), list].spacing(0.0),
        ScrollAxis::Vertical,
    );
    assert_eq!(size.height, 100.0);
    assert_eq!(bounds[1], Rect::from_xywh(0.0, 30.0, 200.0, 70.0));
}

#[test]
fn a_row_scrolls_sideways() {
    let view = hstack![block(90.0, 20.0), block(90.0, 20.0), block(90.0, 20.0)].spacing(10.0);
    let (size, bounds) = check(view, ScrollAxis::Horizontal);
    assert_eq!(size, Size::new(290.0, 100.0));
    assert_eq!(bounds[2], Rect::from_xywh(200.0, 40.0, 90.0, 20.0));

    let view = hstack![block(20.0, 20.0), Spacer::new(), block(20.0, 20.0)].spacing(0.0);
    let (size, bounds) = check(view, ScrollAxis::Horizontal);
    assert_eq!(size.width, 200.0);
    assert_eq!(bounds[2].origin.x, 180.0);
}

#[test]
fn both_axes_grow_independently() {
    let view = vstack![block(300.0, 20.0), block(40.0, 20.0)].spacing(0.0);
    let (size, bounds) = check(view, ScrollAxis::Both);
    assert_eq!(size, Size::new(300.0, 100.0));
    assert_eq!(bounds[1], Rect::from_xywh(130.0, 20.0, 40.0, 20.0));
}

#[test]
fn a_background_shape_covers_all_of_the_content() {
    for (block_height, expected) in [(80.0, 160.0), (20.0, 100.0)] {
        let rows = vstack![block(50.0, block_height), block(50.0, block_height)].spacing(0.0);
        let view = ZStack::new((Rectangle::new(), rows));
        let (size, bounds) = check(view, ScrollAxis::Vertical);
        assert_eq!(size.height, expected);
        assert_eq!(bounds[0], Rect::from_xywh(0.0, 0.0, 200.0, expected));
    }
}

#[test]
fn a_row_as_content_keeps_its_place_in_the_middle_of_the_viewport() {
    let view = HStack::new((block(20.0, 20.0), Rectangle::new().frame_width(20.0))).spacing(0.0);
    let (size, bounds) = check(view, ScrollAxis::Vertical);
    assert_eq!(size.height, 100.0);
    assert_eq!(bounds[0].origin.y, 40.0);
    assert_eq!(bounds[1], Rect::from_xywh(20.0, 0.0, 20.0, 100.0));
}

#[test]
fn views_without_a_size_of_their_own_fill_the_viewport() {
    assert_eq!(
        check(Rectangle::new(), ScrollAxis::Both).0,
        Size::new(200.0, 100.0)
    );
    let aligned = Rectangle::new().alignment(crate::geometry::Alignment::Center);
    assert_eq!(check(aligned, ScrollAxis::Vertical).0.height, 100.0);
}

#[test]
fn a_given_size_stays_as_it_is() {
    let view = vstack![block(50.0, 80.0), block(50.0, 80.0)].spacing(0.0);
    let scroll = ScrollView::new(view.clone()).content_size(0.0, 120.0);
    let pipeline = shown(scroll);
    fn size_of<V: View + Clone + 'static>(_: &V, pipeline: &RenderingPipeline) -> Size {
        content::<V>(pipeline).0
    }
    assert_eq!(size_of(&view, &pipeline).height, 120.0);
}

#[test]
fn rows_added_later_can_be_scrolled_to() {
    #[derive(Clone)]
    struct Rows(State<usize>);
    impl View for Rows {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(crate::element::ComponentElement::new_with_builder(
                self.clone(),
                |view: &Rows| {
                    let rows: Vec<Box<dyn View>> = (0..view.0.get())
                        .map(|_| Box::new(Rectangle::new().frame(50.0, 30.0)) as Box<dyn View>)
                        .collect();
                    Box::new(VStack::new(rows).spacing(0.0)) as Box<dyn View>
                },
            ))
        }
        fn listenables(&self) -> Vec<&dyn Listenable> {
            vec![&self.0]
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }
    let count = State::new(StateId::new(98_001), 2);
    let mut pipeline = shown(ScrollView::new(Rows(count.clone())));
    assert_eq!(content::<Rows>(&pipeline).0.height, 100.0);
    count.set(10);
    for _ in 0..3 {
        let _ = pipeline.render_for_present();
    }
    assert_eq!(content::<Rows>(&pipeline).0.height, 300.0);
}

#[test]
fn a_row_of_cards_in_a_page_is_as_high_as_its_cards() {
    let row = hstack![block(150.0, 40.0), block(150.0, 60.0)];
    let row = ScrollView::new(row).horizontal();
    let page = vstack![row, block(10.0, 200.0)].spacing(10.0);
    let (size, bounds) = check(page, ScrollAxis::Vertical);
    assert_eq!(size, Size::new(200.0, 270.0));
    assert_eq!(bounds[0].size, Size::new(200.0, 60.0));
    assert_eq!(bounds[1].top(), 70.0);

    let column = ScrollView::new(vstack![block(40.0, 90.0), block(60.0, 90.0)]);
    let (size, bounds) = check(
        hstack![column, block(200.0, 10.0)].spacing(10.0),
        ScrollAxis::Horizontal,
    );
    assert_eq!(size, Size::new(270.0, 100.0));
    assert_eq!(bounds[0].size, Size::new(60.0, 100.0));
}
