use scarlet_ui_core::{
    Event, MouseEvent, NavigationLink, NavigationView, ScrollSource, WheelPhase,
    pipeline::RenderingPipeline, platform::WindowDecoration, prelude::*, renderer::PresentedFrame,
};

fn pipeline(content: impl View + Clone) -> RenderingPipeline {
    let window = Window::new("Layered content", content)
        .size(Size::new(400., 300.))
        .decoration(WindowDecoration::NONE)
        .content_safe_area(SafeAreaEdges::NONE)
        .background_color(Color::WHITE)
        .shadow(false)
        .corner_radius(0.);
    let mut p = RenderingPipeline::new();
    p.set_root(window.create_element());
    p.layout_initial();
    p
}

fn shell(p: &RenderingPipeline) -> &dyn Element {
    p.element_tree().root().unwrap().children()[0].as_ref()
}

/// The scroll view of the page that a navigation view shows.
fn scroll_view(navigation: &dyn Element) -> &dyn Element {
    navigation.children()[0].children()[0].as_ref()
}

fn wheel(p: &mut RenderingPipeline, amount: f32) {
    p.handle_event(&Event::Mouse(MouseEvent::Moved { x: 150.0, y: 140.0 }));
    assert!(p.handle_event(&Event::Mouse(MouseEvent::Wheel {
        delta_x: 0.0,
        delta_y: -amount,
        x: 150.0,
        y: 140.0,
        phase: WheelPhase::Moved,
        source: ScrollSource::Trackpad,
    })));
}

#[test]
fn scroll_viewport_underlaps_both_slots_but_first_and_last_items_remain_safe() {
    let mut p = pipeline(
        ContentShell::scrolling(
            ScrollView::new(Rectangle::new().fill(Color::rgb(0., 1., 0.)))
                .vertical()
                .content_size(0., 1000.)
                .wheel_sensitivity(1.),
        )
        .sidebar(Rectangle::new(), 80.)
        .header(Rectangle::new(), 60.),
    );
    p.set_safe_area_insets(EdgeInsets::new(10., 20., 12., 14.));
    p.render_for_present().unwrap();
    let children = shell(&p).children();
    assert_eq!(children[0].bounds(), Rect::from_xywh(74., 64., 326., 236.));
    assert_eq!(children[0].children()[0].position(), Point::new(16., 16.));
    assert_eq!(children[0].children()[0].bounds().size.width, 298.);
    assert_eq!(children[1].bounds(), Rect::from_xywh(90., 20., 298., 60.));
    assert_eq!(children[2].bounds(), Rect::from_xywh(10., 20., 80., 266.));
    wheel(&mut p, 10000.0);
    p.render_for_present().unwrap();
    let viewport = &shell(&p).children()[0];
    assert_eq!(
        viewport.position().y + viewport.children()[0].bounds().bottom(),
        286.
    );
    // Resizing and a new OS reservation do not stack the old chrome insets.
    p.resize(Size::new(600., 400.));
    p.set_safe_area_insets(EdgeInsets::ZERO);
    p.render_for_present().unwrap();
    let children = shell(&p).children();
    assert_eq!(children[0].bounds(), Rect::from_xywh(64., 44., 536., 356.));
    assert_eq!(children[0].children()[0].position().x, 16.);
}

#[test]
fn optional_slots_reserve_only_the_space_they_occupy_and_fixed_content_is_safe() {
    for (header, sidebar) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut view = ContentShell::new(Rectangle::new());
        if header {
            view = view.header(Rectangle::new(), 60.);
        }
        if sidebar {
            view = view.sidebar(Rectangle::new(), 80.);
        }
        let mut p = pipeline(view);
        p.set_safe_area_insets(EdgeInsets::new(10., 20., 12., 14.));
        p.render_for_present().unwrap();
        let left = 10. + if sidebar { 80. } else { 0. };
        let top = 20. + if header { 60. } else { 0. };
        assert_eq!(
            shell(&p).children()[0].bounds(),
            Rect::from_xywh(left, top, 388. - left, 286. - top)
        );
    }
}

#[test]
fn scrolling_repaints_the_live_header_backdrop_without_escaping_the_viewport() {
    let mut p = pipeline(
        ContentShell::scrolling(
            ScrollView::new(Rectangle::new().fill(Color::rgb(1., 0., 0.)))
                .vertical()
                .content_size(0., 1000.)
                .wheel_sensitivity(1.)
                .scrollbar_visibility(ScrollbarVisibility::Never),
        )
        .header(
            Surface::new(Rectangle::new().fill(Color::CLEAR), SurfaceRole::Structural)
                .material(GlassMaterial::regular())
                .corner_radius(0.),
            60.,
        ),
    );
    let PresentedFrame::Cpu { buffer: before, .. } = p.render_for_present().unwrap() else {
        panic!()
    };
    let before_overlap = before.get_pixel(150, 52);
    let before_top = before.get_pixel(150, 4);
    wheel(&mut p, 80.0);
    let PresentedFrame::Cpu { buffer: after, .. } = p.render_for_present().unwrap() else {
        panic!()
    };
    assert_ne!(
        before_overlap,
        after.get_pixel(150, 52),
        "header samples the scrolled content beneath it"
    );
    assert_eq!(
        before_top,
        after.get_pixel(150, 4),
        "underlap stays bounded instead of filling the entire header"
    );
}

#[test]
fn floating_navigation_reserves_underlap_and_disabled_headers_remove_the_slot() {
    let links = (NavigationLink::new("Page", || {
        ScrollView::new(Rectangle::new())
            .vertical()
            .content_size(0., 1000.)
    }),);
    for floating in [true, false] {
        let view = NavigationView::new(links.clone())
            .presentation(NavigationPresentation::Sidebar)
            .sidebar_width(80.)
            .sidebar_style(if floating {
                NavigationSidebarStyle::Floating
            } else {
                NavigationSidebarStyle::Simple
            })
            .header(|| Rectangle::new())
            .header_height(0.);
        let mut p = pipeline(view);
        p.render_for_present().unwrap();
        let navigation = &shell(&p).children()[0];
        assert_eq!(
            navigation.children().len(),
            2,
            "disabled header has no child slot"
        );
        let scroll = scroll_view(navigation.as_ref());
        assert_eq!(
            navigation.children()[0].bounds(),
            if floating {
                Rect::from_xywh(0., 0., 400., 300.)
            } else {
                Rect::from_xywh(80., 0., 320., 300.)
            }
        );
        assert_eq!(
            scroll.children()[0].position(),
            if floating {
                Point::new(96., 8.)
            } else {
                Point::ZERO
            }
        );
    }
}

/// Absolute bounds of the first element matching `predicate`.
fn find_bounds(
    element: &dyn Element,
    parent: Point,
    predicate: &dyn Fn(&dyn Element) -> bool,
) -> Option<Rect> {
    let origin = Point::new(
        parent.x + element.position().x,
        parent.y + element.position().y,
    );
    if predicate(element) {
        return Some(Rect::new(origin, element.bounds().size));
    }
    element
        .children()
        .iter()
        .find_map(|child| find_bounds(child.as_ref(), origin, predicate))
}

fn bounds_of(p: &RenderingPipeline, name: &str) -> Option<Rect> {
    find_bounds(p.element_tree().root()?, Point::ZERO, &|element| {
        element.type_name_debug().contains(name)
    })
}

fn scroll_bounds(p: &RenderingPipeline) -> Rect {
    bounds_of(p, "ScrollViewRenderObject<").expect("a scroll view")
}

const SAFE_PAGE: Rect = Rect {
    origin: Point { x: 106., y: 28. },
    size: Size {
        width: 274.,
        height: 250.,
    },
};

fn navigation_pipeline(page: impl View + Clone + 'static) -> RenderingPipeline {
    let mut p = pipeline(
        NavigationView::new((NavigationLink::new("Page", move || page.clone()),))
            .presentation(NavigationPresentation::Sidebar)
            .sidebar_style(NavigationSidebarStyle::Floating)
            .sidebar_width(80.),
    );
    p.set_safe_area_insets(EdgeInsets::new(10., 20., 12., 14.));
    p.render_for_present().unwrap();
    p
}

#[test]
fn fixed_navigation_pages_stay_inside_the_safe_area_by_default() {
    let page = || Rectangle::new().fill(Color::rgb(1., 0., 0.));
    for (edges, expected) in [
        (SafeAreaEdges::ALL, SAFE_PAGE),
        (SafeAreaEdges::NONE, Rect::from_xywh(0., 0., 400., 300.)),
    ] {
        let mut p = pipeline(
            NavigationView::new((NavigationLink::new("Page", page).content_safe_area(edges),))
                .presentation(NavigationPresentation::Sidebar)
                .sidebar_style(NavigationSidebarStyle::Floating)
                .sidebar_width(80.),
        );
        p.set_safe_area_insets(EdgeInsets::new(10., 20., 12., 14.));
        p.render_for_present().unwrap();
        let page = bounds_of(&p, "RectangleRenderObject").expect("the page rectangle");
        assert_eq!(page, expected, "edges: {edges:?}");
    }
}

#[test]
fn mixed_navigation_pages_are_safe_by_default_and_can_opt_out() {
    let page = || {
        VStack::new((
            Text::new("Fixed heading").frame_height(40.),
            ScrollView::new(Rectangle::new())
                .vertical()
                .content_size(0., 1000.),
        ))
    };
    for (edges, expected) in [
        (SafeAreaEdges::ALL, SAFE_PAGE),
        (SafeAreaEdges::NONE, Rect::from_xywh(0., 0., 400., 300.)),
    ] {
        let mut p = pipeline(
            NavigationView::new((NavigationLink::new("Page", page).content_safe_area(edges),))
                .presentation(NavigationPresentation::Sidebar)
                .sidebar_style(NavigationSidebarStyle::Floating)
                .sidebar_width(80.),
        );
        p.set_safe_area_insets(EdgeInsets::new(10., 20., 12., 14.));
        p.render_for_present().unwrap();
        let page_root = bounds_of(&p, "VStackRenderObject").expect("the page stack");
        assert_eq!(page_root, expected, "edges: {edges:?}");
    }
}

#[test]
fn see_through_wrappers_keep_scrolling_pages_full_bleed() {
    let scroll = || {
        ScrollView::new(Rectangle::new())
            .vertical()
            .content_size(0., 1000.)
    };
    let refreshing = State::new(false);
    let cases: Vec<(&str, AnyView)> = vec![
        ("ScrollView", AnyView::new(scroll())),
        ("Keyed", AnyView::new(scroll().key("page"))),
        (
            "OnGeometryChange",
            AnyView::new(scroll().on_geometry_change(|geometry| geometry.size().width, |_| {})),
        ),
        ("tint", AnyView::new(scroll().tint(Color::rgb(1., 0., 0.)))),
        ("disabled", AnyView::new(scroll().disabled(false))),
        (
            "Either A",
            AnyView::new(Either::<ScrollView<Rectangle>, Rectangle>::A(scroll())),
        ),
        (
            "Either B",
            AnyView::new(Either::<Rectangle, ScrollView<Rectangle>>::B(scroll())),
        ),
        ("Option", AnyView::new(Some(scroll()))),
        ("draggable", AnyView::new(scroll().draggable(1u32))),
        (
            "drop destination",
            AnyView::new(scroll().drop_destination::<u32>(|_, _| {})),
        ),
        (
            "refreshable",
            AnyView::new(scroll().refreshable(refreshing.clone(), || {})),
        ),
        (
            "ContentShell",
            AnyView::new(ContentShell::scrolling(scroll())),
        ),
        (
            "nested NavigationView",
            AnyView::new(
                NavigationView::new((NavigationLink::new("Inner", scroll),))
                    .presentation(NavigationPresentation::Sidebar)
                    .sidebar_style(NavigationSidebarStyle::Floating)
                    .sidebar_width(80.),
            ),
        ),
    ];
    for (name, page) in cases {
        let p = navigation_pipeline(page);
        assert_eq!(
            scroll_bounds(&p),
            Rect::from_xywh(0., 0., 400., 300.),
            "{name}"
        );
    }
}

#[test]
fn geometry_changing_wrappers_treat_scrolling_pages_as_fixed_content() {
    let scroll = || {
        ScrollView::new(Rectangle::new())
            .vertical()
            .content_size(0., 1000.)
    };
    let cases: Vec<(&str, AnyView, Rect)> = vec![
        (
            "fixed height",
            AnyView::new(scroll().frame_height(100.)),
            Rect::from_xywh(106., 28., 274., 100.),
        ),
        (
            "aspect ratio",
            AnyView::new(scroll().aspect_ratio(2.0, ContentMode::Fit)),
            Rect::from_xywh(106., 84.5, 274., 137.),
        ),
        (
            "size constraints",
            AnyView::new(scroll().size_constraints(0., 0., 200., 100.)),
            SAFE_PAGE,
        ),
        (
            "offset",
            AnyView::new(scroll().offset(5., 7.)),
            Rect::from_xywh(111., 35., 274., 250.),
        ),
        (
            "transform",
            AnyView::new(scroll().scale_effect(0.5)),
            SAFE_PAGE,
        ),
    ];
    for (name, page, expected) in cases {
        let p = navigation_pipeline(page);
        assert_eq!(scroll_bounds(&p), expected, "{name}");
    }
}

#[test]
fn table_pages_are_fixed_content_inside_the_safe_area() {
    let table = Table::new(
        State::new(vec![String::from("Row")]),
        |row: &String| row.clone(),
        vec![TableColumn::text("Name", |row: &String| row.clone())],
    );
    let p = navigation_pipeline(AnyView::new(table));
    let table = bounds_of(&p, "TableRenderObject<").expect("the table");
    assert_eq!(table, SAFE_PAGE);
}

#[test]
fn header_controls_receive_hits_before_scrolled_content_beneath_them() {
    use scarlet_ui_core::MouseButton;
    use std::{cell::Cell, rc::Rc};
    let header_clicks = Rc::new(Cell::new(0));
    let content_clicks = Rc::new(Cell::new(0));
    let header = header_clicks.clone();
    let content = content_clicks.clone();
    let mut p = pipeline(
        ContentShell::scrolling(
            ScrollView::new(Rectangle::new().on_click(move || content.set(content.get() + 1)))
                .vertical()
                .content_size(0., 1000.)
                .wheel_sensitivity(1.),
        )
        .header(
            Button::new("Header").on_click(move || header.set(header.get() + 1)),
            60.,
        ),
    );
    p.render_for_present().unwrap();
    wheel(&mut p, 80.0);
    p.render_for_present().unwrap();
    p.handle_event(&Event::Mouse(MouseEvent::Moved { x: 150.0, y: 52.0 }));
    for event in [
        MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x: 150.0,
            y: 52.0,
            click_count: 1,
        },
        MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            x: 150.0,
            y: 52.0,
            click_count: 1,
        },
    ] {
        p.handle_event(&Event::Mouse(event));
    }
    assert_eq!(header_clicks.get(), 1);
    assert_eq!(content_clicks.get(), 0);
}

#[test]
fn navigation_switches_custom_shared_and_hidden_headers_without_stacking_insets() {
    let content = || {
        ScrollView::new(Rectangle::new())
            .vertical()
            .content_size(0., 1000.)
    };
    let nav = NavigationView::new((
        NavigationLink::new("Shared", content),
        NavigationLink::new("Custom", content).custom_header(
            NavigationHeader::new(|| Rectangle::new().frame_height(72.)).automatic_height(),
        ),
        NavigationLink::new("Hidden", content).custom_header(NavigationHeader::hidden()),
    ))
    .header(|| Rectangle::new().frame_height(40.))
    .automatic_header_height()
    .sidebar_width(80.)
    .presentation(NavigationPresentation::Sidebar);
    let selected = nav.selected_index_state().clone();
    let mut p = pipeline(nav);
    for (index, height) in [(0, 40.), (1, 72.), (2, 0.), (0, 40.)] {
        selected.set(index);
        p.render_for_present().unwrap();
        let navigation = &shell(&p).children()[0];
        assert_eq!(navigation.children().len(), if height > 0. { 3 } else { 2 });
        let scroll = scroll_view(navigation.as_ref());
        assert_eq!(
            navigation.children()[0].bounds(),
            Rect::from_xywh(0., 0., 400., 300.)
        );
        assert_eq!(scroll.bounds().size, Size::new(400., 300.));
        assert_eq!(
            scroll.children()[0].position(),
            Point::new(96., if height > 0. { height + 16. } else { 8. })
        );
        if height > 0. {
            assert_eq!(
                navigation.children()[1].bounds(),
                Rect::from_xywh(96., 8., 296., height)
            );
        }
    }
    p.set_safe_area_insets(EdgeInsets::new(10., 20., 12., 14.));
    p.resize(Size::new(600., 400.));
    p.render_for_present().unwrap();
    let navigation = &shell(&p).children()[0];
    assert_eq!(
        navigation.children()[1].bounds(),
        Rect::from_xywh(106., 28., 474., 40.)
    );
    assert_eq!(
        scroll_view(navigation.as_ref()).children()[0].position(),
        Point::new(106., 76.)
    );
}

#[derive(Clone)]
struct LiveNavigationHeader {
    expanded: State<bool>,
    clicks: State<usize>,
}
impl View for LiveNavigationHeader {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(scarlet_ui_core::ComponentElement::new_with_builder(
            self.clone(),
            |v| {
                let clicks = v.clicks.clone();
                Box::new(scarlet_ui_core::vstack! {
                Button::new("Custom control").on_click(move || clicks.set(clicks.get() + 1)).frame_height(40.),
                Rectangle::new().frame_height(if v.expanded.get() { 32. } else { 0. }),
            }.spacing(0.))
            },
        ))
    }
    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.expanded]
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[test]
fn live_header_extensions_relayout_in_both_presentations_preserving_scrolled_content() {
    use scarlet_ui_core::MouseButton;
    for presentation in [
        NavigationPresentation::Sidebar,
        NavigationPresentation::BottomBar,
    ] {
        let expanded = State::new(false);
        let clicks = State::new(0);
        let header = LiveNavigationHeader {
            expanded: expanded.clone(),
            clicks: clicks.clone(),
        };
        let mut p = pipeline(
            NavigationView::new((NavigationLink::new("Page", || {
                ScrollView::new(Rectangle::new())
                    .vertical()
                    .content_size(0., 1000.)
                    .wheel_sensitivity(1.)
            }),))
            .header(move || header.clone())
            .automatic_header_height()
            .presentation(presentation)
            .sidebar_width(80.),
        );
        p.render_for_present().unwrap();
        wheel(&mut p, 80.0);
        p.render_for_present().unwrap();
        let nav = &shell(&p).children()[0];
        let content_id = nav.children()[0].id();
        let scrolled_y = scroll_view(nav.as_ref()).children()[0].position().y;
        assert_eq!(nav.children()[1].bounds().size.height, 40.);
        for (is_expanded, height) in [(true, 72.), (false, 40.)] {
            expanded.set(is_expanded);
            p.render_for_present().unwrap();
            let nav = &shell(&p).children()[0];
            assert_eq!(nav.children()[1].bounds().size.height, height);
            assert_eq!(nav.children()[0].id(), content_id);
            assert_eq!(
                scroll_view(nav.as_ref()).children()[0].position().y,
                scrolled_y + height - 40.
            );
        }
        p.handle_event(&Event::Mouse(MouseEvent::Moved { x: 240.0, y: 20.0 }));
        for event in [
            MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x: 240.0,
                y: 20.0,
                click_count: 1,
            },
            MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: 240.0,
                y: 20.0,
                click_count: 1,
            },
        ] {
            p.handle_event(&Event::Mouse(event));
        }
        assert_eq!(
            clicks.get(),
            1,
            "custom controls remain interactive above scrolled content"
        );
    }
}
