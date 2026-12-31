//! What a shape cuts off is not seen and cannot be hit.
use scarlet_ui_core::drawing::Outline;
use scarlet_ui_core::element::ComponentElement;
use scarlet_ui_core::{event::*, generate_state_id, pipeline::RenderingPipeline, prelude::*};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A window of 200 by 120 with white behind everything.
struct Host {
    pipeline: RenderingPipeline,
    now: u64,
}

impl Host {
    fn new(view: impl View + Clone + 'static) -> Self {
        Self::at(view, 1000)
    }

    fn at(view: impl View + Clone + 'static, scale: u32) -> Self {
        let content = view
            .frame(200.0, 120.0)
            .content_alignment(Alignment::TopLeading);
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_scale_milli(scale);
        pipeline.set_root(
            Window::new("Test", content)
                .decorated(false)
                .shadow(false)
                .corner_radius(0.0)
                .background_color(Color::WHITE)
                .size(Size::new(200.0, 120.0))
                .create_element(),
        );
        pipeline.layout_initial();
        let mut host = Self { pipeline, now: 1 };
        host.frame();
        host
    }

    fn frame(&mut self) {
        let _ = self.pipeline.render_for_present().unwrap();
    }

    fn mouse(&mut self, event: MouseEvent) {
        self.pipeline.handle_event(&Event::Mouse(event));
    }

    fn click(&mut self, x: f32, y: f32) {
        let (button, click_count) = (MouseButton::Left, 1);
        self.mouse(MouseEvent::Moved { x, y });
        self.mouse(MouseEvent::ButtonPressed {
            button,
            x,
            y,
            click_count,
        });
        self.mouse(MouseEvent::ButtonReleased {
            button,
            x,
            y,
            click_count,
        });
    }

    fn tap(&mut self, x: f32, y: f32) {
        for phase in [TouchPhase::Down, TouchPhase::Up] {
            self.now += 10;
            let ns = self.now * 1_000_000;
            let change = TouchChange::new(0, self.now, ns, 1, phase, x, y, None, None);
            let frame = TouchFrame::new(0, self.now, ns, vec![change]);
            self.pipeline.handle_event(&Event::TouchFrame(frame));
        }
    }

    /// Tells whether the view is seen at a point, or nothing for its edge.
    fn seen(&mut self) -> impl Fn(f32, f32) -> Option<bool> + use<> {
        self.pipeline.request_redraw();
        let pixels = self.pipeline.render().unwrap().clone();
        let scale = pixels.width() as f32 / 200.0;
        move |x, y| match pixels.get_pixel((x * scale) as u32, (y * scale) as u32) {
            Some(pixel) if pixel == Color::BLUE.to_bgra() => Some(true),
            Some(pixel) if pixel != Color::WHITE.to_bgra() => None,
            _ => Some(false),
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.pipeline.teardown();
    }
}

/// Counts clicks on itself, by mouse or finger.
fn target(width: f32, height: f32) -> (impl View + Clone + 'static, Rc<Cell<u32>>) {
    let clicks = Rc::new(Cell::new(0));
    let count = clicks.clone();
    let view = Rectangle::new()
        .fill(Color::BLUE)
        .frame(width, height)
        .on_click(move || count.set(count.get() + 1));
    (view, clicks)
}

fn taken(clicks: &Rc<Cell<u32>>) -> bool {
    clicks.replace(0) > 0
}

/// Points all over the window.
fn points() -> impl Iterator<Item = (f32, f32)> {
    (0..17).flat_map(|y| (0..28).map(move |x| (x as f32 * 7.0 + 0.5, y as f32 * 7.0 + 0.5)))
}

/// At each point, a click is taken if and only if the view is seen there.
fn hits_what_shows(host: &mut Host, clicks: &Rc<Cell<u32>>, what: &str) {
    let mut found = 0;
    let seen = host.seen();
    for (x, y) in points() {
        let around = [(0.0, 0.0), (-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)];
        let around = around.map(|(dx, dy)| seen((x + dx).max(0.0), (y + dy).max(0.0)));
        let (Some(shows), true) = (around[0], around.iter().all(|it| *it == around[0])) else {
            continue;
        };
        found += u32::from(shows);
        host.click(x, y);
        assert_eq!(taken(clicks), shows, "{what}: click at {x}, {y}");
        host.tap(x, y);
        assert_eq!(taken(clicks), shows, "{what}: tap at {x}, {y}");
    }
    assert!(found > 8, "{what}: {found} points");
}

#[test]
fn clicks_and_touches_go_where_the_view_is_seen() {
    for scale in [1000, 2000] {
        let check = |view: AnyView, clicks: &Rc<Cell<u32>>, what: &str| {
            let mut host = Host::at(view, scale);
            hits_what_shows(&mut host, clicks, what);
        };
        let (view, clicks) = target(120.0, 60.0);
        check(
            AnyView::new(view.clone().clip_shape(Circle)),
            &clicks,
            "circle",
        );
        check(
            AnyView::new(view.clone().clip_shape(Capsule)),
            &clicks,
            "capsule",
        );
        let rounded = view.clone().clip_shape(RoundedRectangle::new(24.0));
        check(AnyView::new(rounded), &clicks, "rounded");
        check(
            AnyView::new(view.clone().clip_radius(24.0)),
            &clicks,
            "radius",
        );
        check(AnyView::new(view.clone().clip()), &clicks, "bounds");
        let turned = view.clone().clip_shape(Capsule);
        let turned = turned.rotation_effect(35.0).scale_effect(0.75);
        check(AnyView::new(turned.offset(30.0, 20.0)), &clicks, "turned");
        let nested = view.clone().clip_shape(Capsule).offset(20.0, 8.0);
        let nested = nested.frame(120.0, 80.0).clip_shape(Circle);
        check(AnyView::new(nested), &clicks, "nested");
        let scrolled = VStack::new((Spacer::new().frame(10.0, 20.0), view.clip_shape(Circle)));
        let scrolled = ScrollView::new(scrolled).frame(120.0, 70.0);
        check(
            AnyView::new(scrolled.clip_shape(Capsule)),
            &clicks,
            "scrolled",
        );
    }
}

/// The view behind gets what the corners do not take.
#[test]
fn a_corner_lets_through_to_what_is_behind() {
    let (behind, below) = target(80.0, 80.0);
    let (front, above) = target(80.0, 80.0);
    let layers = ZStack::new((behind, front.clip_shape(Circle)));
    let mut host = Host::new(layers.alignment(Alignment::TopLeading));
    for (x, y, is_above) in [(40.0, 40.0, true), (4.0, 4.0, false), (76.0, 76.0, false)] {
        host.click(x, y);
        assert_eq!((taken(&above), taken(&below)), (is_above, !is_above));
        host.tap(x, y);
        assert_eq!((taken(&above), taken(&below)), (is_above, !is_above));
    }
}

#[test]
fn the_pointer_leaves_at_the_edge_of_the_shape() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (enter, exit) = (seen.clone(), seen.clone());
    let (view, clicks) = target(80.0, 80.0);
    let view = view
        .on_hover(move || enter.borrow_mut().push("enter"))
        .on_exit(move || exit.borrow_mut().push("exit"));
    let mut host = Host::new(view.clip_shape(Circle));
    host.mouse(MouseEvent::Moved { x: 4.0, y: 4.0 });
    assert!(seen.borrow().is_empty());
    host.mouse(MouseEvent::Moved { x: 40.0, y: 40.0 });
    assert_eq!(*seen.borrow(), ["enter"]);
    host.mouse(MouseEvent::Moved { x: 4.0, y: 76.0 });
    assert_eq!(*seen.borrow(), ["enter", "exit"]);
    assert!(!taken(&clicks));
}

#[test]
fn a_press_that_ends_in_a_corner_is_no_click() {
    let clicks = Rc::new(Cell::new(0));
    let count = clicks.clone();
    let button = Button::new("").on_click(move || count.set(count.get() + 1));
    let mut host = Host::new(button.frame(80.0, 80.0).clip_shape(Circle));
    for (end, is_click) in [(44.0, true), (4.0, false)] {
        let (button, click_count) = (MouseButton::Left, 1);
        host.mouse(MouseEvent::Moved { x: 40.0, y: 40.0 });
        host.mouse(MouseEvent::ButtonPressed {
            button,
            x: 40.0,
            y: 40.0,
            click_count,
        });
        host.mouse(MouseEvent::Moved { x: end, y: end });
        host.mouse(MouseEvent::ButtonReleased {
            button,
            x: end,
            y: end,
            click_count,
        });
        assert_eq!(taken(&clicks), is_click);
    }
}

/// Another shape and another size are cut and hit at once, without a new view.
#[test]
fn a_shape_follows_its_view() {
    #[derive(Clone, PartialEq)]
    enum Avatar {
        Round,
        Square,
        Nothing,
    }
    impl Shape for Avatar {
        fn outline(&self, bounds: Rect) -> Outline {
            match self {
                Self::Round => Circle.outline(bounds),
                Self::Square => RoundedRectangle::new(0.0).outline(bounds),
                Self::Nothing => Outline::rounded_rect(Rect::default(), 0.0),
            }
        }
    }
    #[derive(Clone)]
    struct Picture(State<(Avatar, f32)>, Rc<Cell<u32>>);
    impl View for Picture {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
                let ((shape, side), count) = (view.0.get(), view.1.clone());
                let square = Rectangle::new().fill(Color::BLUE).frame(side, side);
                let click = square.on_click(move || count.set(count.get() + 1));
                Box::new(click.clip_shape(shape))
            }))
        }

        fn listenables(&self) -> Vec<&dyn Listenable> {
            vec![&self.0]
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }
    let state = State::new(generate_state_id(), (Avatar::Round, 40.0));
    let clicks = Rc::new(Cell::new(0));
    let mut host = Host::new(Picture(state.clone(), clicks.clone()));
    let check = |host: &mut Host, expected: [bool; 3]| {
        host.frame();
        let seen = host.seen();
        for (at, is_inside) in [2.5, 20.5, 60.5].into_iter().zip(expected) {
            assert_eq!(seen(at, at), Some(is_inside), "at {at}");
            host.click(at, at);
            assert_eq!(taken(&clicks), is_inside, "at {at}");
        }
    };
    check(&mut host, [false, true, false]);
    state.set((Avatar::Square, 40.0));
    check(&mut host, [true, true, false]);
    state.set((Avatar::Round, 80.0));
    check(&mut host, [false, true, true]);
    state.set((Avatar::Nothing, 80.0));
    check(&mut host, [false, false, false]);
    state.set((Avatar::Square, 80.0));
    check(&mut host, [true, true, true]);
}
