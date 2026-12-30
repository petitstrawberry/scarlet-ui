//! Test tuple-based containers

#[cfg(test)]
mod tests {
    use crate::element::LayoutConstraints;
    use crate::geometry::Size;
    use crate::view::{View, ViewExt};
    use crate::views::containers::{HStack, VStack, ZStack};
    use crate::views::{CanvasView, Text};
    use alloc::rc::Rc;

    // Count work instead of asserting wall-clock timing. The old size-based
    // greedy heuristic repeatedly laid out overflowing intrinsic subtrees.
    struct CountedLeaf {
        calls: Rc<core::cell::Cell<usize>>,
        size: Size,
        fills_height: bool,
    }

    impl crate::element::ElementRenderObject for CountedLeaf {
        fn layout(&mut self, constraints: LayoutConstraints) -> Size {
            let calls = self.calls.get() + 1;
            assert!(calls <= 512, "deep intrinsic layout repeated its subtrees");
            self.calls.set(calls);
            self.size = constraints.constrain(Size::new(
                16.0,
                if self.fills_height {
                    constraints.max_height
                } else {
                    16.0
                },
            ));
            self.size
        }
        fn size(&self) -> Size {
            self.size
        }
        fn fill_height(&self) -> bool {
            self.fills_height
        }
        fn render(&mut self) {}
        fn as_any(&self) -> &dyn core::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
            self
        }
    }

    #[test]
    fn deep_intrinsic_stacks_measure_each_leaf_once() {
        use crate::element::{Element, RenderElement};
        use crate::geometry::Alignment;
        use alloc::{boxed::Box, vec};

        for vertical in [true, false] {
            let calls = Rc::new(core::cell::Cell::new(0));
            let leaf = || {
                Box::new(RenderElement::new(
                    Text::new("leaf"),
                    CountedLeaf {
                        calls: calls.clone(),
                        size: Size::ZERO,
                        fills_height: false,
                    },
                )) as Box<dyn Element>
            };
            let mut tree = leaf();
            for _ in 0..64 {
                let children = vec![leaf(), tree];
                tree = if vertical {
                    Box::new(RenderElement::with_children(
                        Text::new("stack"),
                        super::super::vstack::VStackRenderObject::new(0.0, Alignment::Leading),
                        children,
                    ))
                } else {
                    Box::new(RenderElement::with_children(
                        Text::new("stack"),
                        super::super::hstack::HStackRenderObject::new(0.0, Alignment::Leading),
                        children,
                    ))
                };
            }
            assert_eq!(
                tree.layout(LayoutConstraints::loose(800.0, 800.0)),
                if vertical {
                    Size::new(16.0, 800.0)
                } else {
                    Size::new(800.0, 16.0)
                }
            );
            if vertical {
                assert_eq!(calls.get(), 65);
            } else {
                // Rows that overflow lay their leaf out once more to narrow
                // it; nested stacks that already fill their row are not
                // repeated, so the count stays linear in the depth.
                assert!(calls.get() < 2 * 65, "{} leaf layouts", calls.get());
            }
        }
    }

    #[test]
    fn overflowing_rows_shorten_long_labels_first_and_keep_fixed_items() {
        use crate::views::Spacer;
        let long = "a_rather_long_file_name_that_does_not_fit.rs";
        for width in [400.0, 160.0, 120.0, 70.0] {
            let mut row = HStack::new((
                Text::new("").frame(16.0, 16.0),
                Text::new(long).font_size(13.0),
                Text::new("src/views").font_size(11.0),
                Spacer::new(),
                Text::new("M").font_size(11.0),
                Text::new("+").frame(26.0, 20.0),
            ))
            .spacing(4.0)
            .create_element();
            let size = row.layout(LayoutConstraints::tight(width, 27.0));
            assert_eq!(size.width, width);
            let children = row.children();
            let right = |i: usize| children[i].position().x + children[i].bounds().size.width;
            // Everything stays inside the row, in order.
            for i in 0..children.len() {
                assert!(
                    right(i) <= width + 0.5,
                    "width {width}: child {i} ends at {}",
                    right(i)
                );
            }
            // The fixed icon and button keep their size; the mark stays whole.
            assert_eq!(children[0].bounds().size.width, 16.0);
            assert_eq!(children[5].bounds().size.width, 26.0);
            let mark = crate::graphics::measure_text_sized("M", 11.0).0 as f32;
            if width >= 120.0 {
                assert_eq!(children[4].bounds().size.width, mark, "width {width}");
            }
            if width < 300.0 {
                // The long label gave way first.
                let natural = crate::graphics::measure_text_sized(long, 13.0).0 as f32;
                assert!(children[1].bounds().size.width < natural);
            }
        }
    }

    #[test]
    fn a_filling_text_view_in_a_loose_stack_takes_the_offered_width() {
        use crate::state::{State, generate_state_id};
        use crate::views::{TextSelection, TextView};
        // A text view measured without a width limit asks for 400 px; the
        // stack must still stay within what its parent offers.
        let text = State::new(generate_state_id(), alloc::string::String::new());
        let selection = State::new(generate_state_id(), TextSelection::default());
        let mut column = VStack::new((
            Text::new("main"),
            TextView::new(text, selection).frame(f32::INFINITY, 76.0),
            Text::new("Commit").frame(f32::INFINITY, 28.0),
        ))
        .create_element();
        let size = column.layout(LayoutConstraints::loose(210.0, 400.0));
        assert_eq!(size.width, 210.0);
        for child in &column.children()[1..] {
            assert_eq!(child.bounds().size.width, 210.0);
        }
    }

    #[test]
    fn scroll_view_and_spacer_keep_remaining_space_between_fixed_siblings() {
        use crate::views::{Rectangle, ScrollView, Spacer};
        let mut vertical = VStack::new((
            Text::new("header").frame(20.0, 20.0),
            ScrollView::new(Rectangle::new().frame(80.0, 1000.0))
                .frame_width(80.0)
                .padding(0.0),
            Text::new("footer").frame(20.0, 30.0),
        ))
        .spacing(5.0)
        .create_element();
        vertical.layout(LayoutConstraints::tight(100.0, 200.0));
        assert_eq!(vertical.children()[1].bounds().size.height, 140.0);
        assert_eq!(vertical.children()[2].position().y, 170.0);

        let mut horizontal = HStack::new((
            Text::new("left").frame(20.0, 20.0),
            ScrollView::new(Rectangle::new().frame(1000.0, 80.0))
                .horizontal()
                .frame_height(80.0)
                .padding(0.0),
            Text::new("right").frame(30.0, 20.0),
        ))
        .spacing(5.0)
        .create_element();
        horizontal.layout(LayoutConstraints::tight(200.0, 100.0));
        assert_eq!(horizontal.children()[1].bounds().size.width, 140.0);
        assert_eq!(horizontal.children()[2].position().x, 170.0);

        let mut spacer = VStack::new((
            Text::new("header").frame(20.0, 20.0),
            Spacer::new(),
            Text::new("footer").frame(20.0, 30.0),
        ))
        .spacing(5.0)
        .create_element();
        spacer.layout(LayoutConstraints::tight(100.0, 200.0));
        let allocated = spacer.children()[1].last_layout_constraints().unwrap();
        assert_eq!(allocated.min_height, 140.0);
        assert_eq!(allocated.max_height, 140.0);
        assert_eq!(spacer.children()[2].position().y, 170.0);
    }

    fn fixed(size: f32) -> impl View + Clone {
        Text::new("").frame(size, size)
    }

    fn scroller() -> crate::views::ScrollView<impl View + Clone> {
        crate::views::ScrollView::new(fixed(900.0)).both_axes()
    }

    /// Lays out a column and the same row, turned, and returns the extents of
    /// the children along the stack with that of the stack across.
    fn along_both_axes(
        children: fn(bool) -> alloc::vec::Vec<alloc::boxed::Box<dyn View>>,
        constraints: LayoutConstraints,
    ) -> [(alloc::vec::Vec<(f32, f32)>, f32); 2] {
        [true, false].map(|vertical| {
            let children = children(vertical);
            let turned = LayoutConstraints {
                min_width: constraints.min_height,
                max_width: constraints.max_height,
                min_height: constraints.min_width,
                max_height: constraints.max_width,
            };
            let (mut element, constraints) = if vertical {
                (
                    VStack::new(children).spacing(5.0).create_element(),
                    constraints,
                )
            } else {
                (HStack::new(children).spacing(5.0).create_element(), turned)
            };
            let size = element.layout(constraints);
            let extents = element.children().iter().map(|child| {
                let (origin, size) = (child.position(), child.bounds().size);
                if vertical {
                    (origin.y, size.height)
                } else {
                    (origin.x, size.width)
                }
            });
            (
                extents.collect(),
                if vertical { size.width } else { size.height },
            )
        })
    }

    #[test]
    fn a_filling_view_takes_what_fixed_views_leave_before_a_spacer() {
        use crate::views::Spacer;
        use alloc::{boxed::Box, vec};
        for constraints in [
            LayoutConstraints::tight(300.0, 200.0),
            LayoutConstraints::loose(300.0, 200.0),
            // As in a page that scrolls.
            LayoutConstraints::new(0.0, 300.0, 200.0, f32::INFINITY),
        ] {
            for (extents, across) in along_both_axes(
                |_| {
                    vec![
                        Box::new(scroller()),
                        Box::new(Spacer::new()),
                        Box::new(fixed(20.0)),
                    ]
                },
                constraints,
            ) {
                assert_eq!(extents, [(0.0, 170.0), (175.0, 0.0), (180.0, 20.0)]);
                // The filling view counts across the stack, too.
                assert_eq!(across, 300.0);
            }
            for (extents, _) in along_both_axes(
                |_| {
                    vec![
                        Box::new(fixed(20.0)),
                        Box::new(Spacer::new()),
                        Box::new(scroller()),
                        Box::new(scroller()),
                    ]
                },
                constraints,
            ) {
                assert_eq!(
                    extents,
                    [(0.0, 20.0), (25.0, 0.0), (30.0, 82.5), (117.5, 82.5)]
                );
            }
        }
    }

    #[test]
    fn a_limited_filling_view_leaves_the_rest_to_others_and_then_to_spacers() {
        use crate::views::Spacer;
        use alloc::{boxed::Box, vec};
        fn limited(vertical: bool) -> Box<dyn View> {
            if vertical {
                Box::new(scroller().frame_width(40.0).max_height(60.0))
            } else {
                Box::new(scroller().frame_height(40.0).max_width(60.0))
            }
        }
        for constraints in [
            LayoutConstraints::tight(300.0, 200.0),
            LayoutConstraints::new(0.0, 300.0, 200.0, f32::INFINITY),
        ] {
            for (extents, _) in along_both_axes(
                |vertical| {
                    vec![
                        limited(vertical),
                        Box::new(Spacer::new()),
                        Box::new(fixed(20.0)),
                    ]
                },
                constraints,
            ) {
                // A spacer reports no size, but what follows it is at the end.
                assert_eq!(extents, [(0.0, 60.0), (65.0, 0.0), (180.0, 20.0)]);
            }
            for (extents, _) in along_both_axes(
                |vertical| {
                    vec![
                        Box::new(scroller()),
                        Box::new(Spacer::new()),
                        limited(vertical),
                    ]
                },
                constraints,
            ) {
                assert_eq!(extents, [(0.0, 130.0), (135.0, 0.0), (140.0, 60.0)]);
            }
        }
    }

    #[test]
    fn a_scroller_next_to_a_spacer_keeps_its_position() {
        use crate::element::Element;
        use crate::event::{Event, MouseEvent, Phase, ScrollSource, WheelPhase};
        use crate::views::{ScrollView, ScrollViewRenderObject, Spacer};
        fn offset<V: View + Clone + 'static>(_: &ScrollView<V>, element: &dyn Element) -> f32 {
            let object = element.render_object().unwrap().as_any();
            let object = object.downcast_ref::<ScrollViewRenderObject<V>>();
            object.unwrap().offset().1
        }
        let view = scroller();
        let limited = scroller().frame_width(40.0).max_height(60.0);
        let mut stack = VStack::new((limited, view.clone(), Spacer::new(), fixed(20.0)))
            .spacing(0.0)
            .create_element();
        let constraints = LayoutConstraints::tight(300.0, 200.0);
        stack.layout(constraints);
        let wheel = Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -100_000.0,
            x: 10.0,
            y: 10.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        });
        assert!(stack.children_mut()[1].handle_event(&wheel, Phase::Target));
        // At the end: 900 of content in a viewport of 120.
        assert_eq!(offset(&view, stack.children()[1].as_ref()), 780.0);
        stack.layout(constraints);
        assert_eq!(offset(&view, stack.children()[1].as_ref()), 780.0);
    }

    #[test]
    fn a_filling_view_next_to_a_spacer_is_laid_out_for_its_place_only() {
        use crate::element::{Element, RenderElement};
        use crate::geometry::Alignment;
        use crate::views::Spacer;
        use alloc::{boxed::Box, vec};
        let calls = Rc::new(core::cell::Cell::new(0));
        let filler = Box::new(RenderElement::new(
            Text::new("filler"),
            CountedLeaf {
                calls: calls.clone(),
                size: Size::ZERO,
                fills_height: true,
            },
        ));
        let mut stack = RenderElement::with_children(
            Text::new("stack"),
            super::super::vstack::VStackRenderObject::new(0.0, Alignment::Leading),
            vec![filler, Spacer::new().create_element()],
        );
        stack.layout(LayoutConstraints::tight(100.0, 200.0));
        assert_eq!(stack.children()[0].bounds().size.height, 200.0);
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn test_vstack_tuple() {
        // Test creating a VStack with a 2-tuple
        let stack = VStack::new((Text::new("Hello"), Text::new("World"))).spacing(10.0);

        let mut element = stack.create_element();
        let size = element.layout(LayoutConstraints::loose(200.0, 200.0));
        assert!(!size.is_zero());
    }

    #[test]
    fn test_vstack_empty() {
        // Test creating an empty VStack
        let stack = VStack::new(());
        let mut element = stack.create_element();
        let size = element.layout(LayoutConstraints::loose(200.0, 200.0));
        assert_eq!(size, Size::ZERO);
    }

    #[test]
    fn test_hstack_tuple() {
        // Test creating an HStack with a 3-tuple
        let stack =
            HStack::new((Text::new("Left"), Text::new("Middle"), Text::new("Right"))).spacing(5.0);

        let mut element = stack.create_element();
        let size = element.layout(LayoutConstraints::loose(200.0, 200.0));
        assert!(!size.is_zero());
    }

    #[test]
    fn test_zstack_tuple() {
        // Test creating a ZStack with a 2-tuple
        let stack = ZStack::new((Text::new("Background"), Text::new("Foreground")));

        let mut element = stack.create_element();
        let size = element.layout(LayoutConstraints::loose(200.0, 200.0));
        assert!(!size.is_zero());
    }

    #[test]
    fn nested_same_type_update_preserves_elements_and_render_object() {
        let first =
            VStack::new((CanvasView::new(80.0, 40.0, Rc::new(|_, _, _| {})).frame(80.0, 40.0),));
        let mut element = first.create_element();
        element.layout(LayoutConstraints::loose(200.0, 200.0));

        let root_id = element.id();
        let frame_id = element.children()[0].id();
        let canvas_id = element.children()[0].children()[0].id();
        let render_object_address = element.children()[0].children()[0]
            .render_object()
            .expect("Canvas should own a render object")
            as *const dyn crate::element::ElementRenderObject
            as *const ();

        let next =
            VStack::new((CanvasView::new(80.0, 40.0, Rc::new(|_, _, _| {})).frame(80.0, 40.0),));
        assert!(matches!(
            element.update(&next),
            crate::element::UpdateResult::Updated
        ));

        assert_eq!(element.id(), root_id);
        assert_eq!(element.children()[0].id(), frame_id);
        assert_eq!(element.children()[0].children()[0].id(), canvas_id);
        let next_render_object_address = element.children()[0].children()[0]
            .render_object()
            .expect("Canvas should retain its render object")
            as *const dyn crate::element::ElementRenderObject
            as *const ();
        assert_eq!(next_render_object_address, render_object_address);
    }
}
