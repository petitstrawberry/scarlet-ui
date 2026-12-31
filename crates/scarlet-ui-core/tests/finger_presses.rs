//! What a finger holds down looks like that, and only for as long as it does.
//! Every test compares pictures, through the whole pipeline.
use core::time::Duration;
use scarlet_ui_core::{
    NavigationLink, NavigationView, accessibility::AccessibilityRole, event::*, generate_state_id,
    pipeline::RenderingPipeline, prelude::*, renderer::PresentedFrame,
};
use std::vec::Vec;

const WIDTH: u32 = 320;
const HEIGHT: u32 = 340;
/// A place with nothing in it.
const AWAY: Point = Point { x: 2.0, y: 338.0 };

fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

struct Host {
    pipeline: RenderingPipeline,
    pixels: Vec<u32>,
    now: u64,
}

impl Host {
    /// The view is in the upper left corner, 20 points from the edges, and can
    /// be scrolled away.
    fn new(view: impl View + Clone + 'static) -> Self {
        let size = Size::new(WIDTH as f32, HEIGHT as f32);
        let below = Rectangle::new().fill(Color::CLEAR).frame(size.width, 600.0);
        let page = VStack::new((view.padding(20.0), below)).alignment(Alignment::Leading);
        let content = ScrollView::new(page).scrollbar_visibility(ScrollbarVisibility::Never);
        let window = Window::new("Test", content).decorated(false).shadow(false);
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(window.size(size).create_element());
        pipeline.layout_initial();
        let mut host = Self {
            pipeline,
            pixels: Vec::new(),
            now: 1,
        };
        host.rest();
        host
    }

    /// Present only what has changed.
    fn frame(&mut self) {
        if let PresentedFrame::Cpu { buffer, .. } = self.pipeline.render_for_present().unwrap() {
            let places =
                (0..buffer.height()).flat_map(|y| (0..buffer.width()).map(move |x| (x, y)));
            self.pixels = places
                .map(|(x, y)| buffer.get_pixel(x, y).unwrap())
                .collect();
        }
    }

    /// The picture once nothing moves any more.
    fn rest(&mut self) -> Vec<u32> {
        self.frame();
        for _ in 0..200 {
            if !self.pipeline.has_visual_animation() && !self.pipeline.has_dirty() {
                return self.pixels.clone();
            }
            self.pipeline
                .advance_visual_animations(Duration::from_millis(16));
            self.frame();
        }
        panic!("it comes to rest");
    }

    fn touch(&mut self, phase: TouchPhase, at: Point) {
        self.now += 20;
        let ns = self.now * 1_000_000;
        let change = TouchChange::new(0, self.now, ns, 1, phase, at.x, at.y, None, None);
        let frame = TouchFrame::new(0, self.now, ns, vec![change]);
        self.pipeline.handle_event(&Event::TouchFrame(frame));
    }

    fn finger(&mut self, phase: TouchPhase, at: Point) -> Vec<u32> {
        self.touch(phase, at);
        self.rest()
    }

    fn tap(&mut self, at: Point) -> Vec<u32> {
        self.touch(TouchPhase::Down, at);
        self.finger(TouchPhase::Up, at)
    }

    /// Scroll with a finger, and look before it is lifted.
    fn scroll(&mut self, from: Point) -> Vec<u32> {
        self.finger(TouchPhase::Down, from);
        let mut at = from;
        for _ in 0..4 {
            at.y -= 5.0;
            self.touch(TouchPhase::Move, at);
        }
        let scrolled = self.rest();
        self.touch(TouchPhase::Cancel, at);
        scrolled
    }

    fn move_mouse(&mut self, to: Point) -> Vec<u32> {
        let Point { x, y } = to;
        self.pipeline
            .handle_event(&Event::Mouse(MouseEvent::Moved { x, y }));
        self.rest()
    }

    fn press_mouse(&mut self, at: Point) -> Vec<u32> {
        self.move_mouse(at);
        let Point { x, y } = at;
        let press = MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            click_count: 1,
            x,
            y,
        };
        self.pipeline.handle_event(&Event::Mouse(press));
        self.rest()
    }

    fn release_mouse(&mut self, at: Point) -> Vec<u32> {
        let Point { x, y } = at;
        let release = MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            click_count: 1,
            x,
            y,
        };
        self.pipeline.handle_event(&Event::Mouse(release));
        self.rest()
    }

    /// The places of all views with a role.
    fn all(&self, role: AccessibilityRole) -> Vec<Rect> {
        let tree = self.pipeline.accessibility_tree();
        let nodes = tree.nodes.iter();
        nodes
            .filter(|node| node.properties.role == role)
            .map(|node| node.bounds)
            .collect()
    }
}

/// The smallest rectangle around everything that is different.
fn difference(a: &[u32], b: &[u32]) -> Option<Rect> {
    let places = a.iter().zip(b).enumerate().filter(|(_, (a, b))| a != b);
    let places = places.map(|(index, _)| (index as u32 % WIDTH, index as u32 / WIDTH));
    let (left, top, right, bottom) = places.fold((WIDTH, HEIGHT, 0, 0), |all, (x, y)| {
        let (left, top, right, bottom) = all;
        (left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1))
    });
    (left < right).then(|| {
        let size = (right - left, bottom - top);
        Rect::from_xywh(left as f32, top as f32, size.0 as f32, size.1 as f32)
    })
}

/// A finger shows what it holds, until it is lifted, scrolls or is taken away.
/// Returns the pictures at rest and below the finger.
#[track_caller]
fn follows_a_finger<V: View + Clone + 'static>(
    view: impl Fn() -> V,
    at: impl Fn(&Host) -> Point,
) -> (Vec<u32>, Vec<u32>) {
    let mut host = Host::new(view());
    let at = at(&host);
    let held = host.finger(TouchPhase::Down, at);
    // A touch gives the focus, which stays.
    let rest = host.finger(TouchPhase::Cancel, at);
    assert!(difference(&held, &rest).is_some(), "a finger shows");
    assert_eq!(difference(&host.finger(TouchPhase::Down, at), &held), None);
    assert_eq!(
        difference(&host.finger(TouchPhase::Cancel, at), &rest),
        None
    );

    let scrolled = host.scroll(at);
    let mut other = Host::new(view());
    other.finger(TouchPhase::Down, at);
    other.finger(TouchPhase::Cancel, at);
    let beside = other.scroll(AWAY);
    assert!(difference(&beside, &rest).is_some());
    assert_eq!(difference(&scrolled, &beside), None, "it scrolls");

    // The end is the same as that of a click.
    let tapped = Host::new(view()).tap(at);
    let mut mouse = Host::new(view());
    mouse.press_mouse(at);
    mouse.release_mouse(at);
    let clicked = mouse.move_mouse(AWAY);
    assert_eq!(difference(&tapped, &clicked), None, "tap");
    (rest, held)
}

/// The same picture as with the mouse.
#[track_caller]
fn looks_like_the_mouse(view: impl View + Clone + 'static, held: &[u32], at: Point) {
    let mouse = Host::new(view).press_mouse(at);
    assert_eq!(difference(held, &mouse), None, "as with the mouse");
}

#[test]
fn a_link() {
    let view = || {
        let link = TextSpan::new("A link to somewhere").link("https://example.com");
        RichText::new(link).on_link(|_| {})
    };
    let at = Point::new(40.0, 28.0);
    let (_, held) = follows_a_finger(view, |_| at);
    looks_like_the_mouse(view(), &held, at);
}

#[test]
fn a_select() {
    let options = || ["One", "Two", "Three"].map(String::from).to_vec();
    for style in [SelectStyle::Form, SelectStyle::Menu] {
        let view = || Select::new(options(), state(0)).width(160.0).style(style);
        let at = Point::new(170.0, 32.0);
        let (_, held) = follows_a_finger(view, |_| at);
        looks_like_the_mouse(view(), &held, at);

        // And an option of the open list.
        let chosen = state(0);
        let mut host = Host::new(
            Select::new(options(), chosen.clone())
                .width(160.0)
                .style(style),
        );
        let open = host.tap(at);
        let option = host.all(AccessibilityRole::ListBoxOption)[2].center();
        let held = host.finger(TouchPhase::Down, option);
        assert!(difference(&held, &open).is_some());
        let cancelled = host.finger(TouchPhase::Cancel, option);
        assert_eq!(difference(&cancelled, &open), None);
        host.tap(option);
        assert_eq!(chosen.get(), 2);
    }
}

#[test]
fn a_slider() {
    let value = state(0.5);
    let view = || Slider::new(value.clone()).frame_width(200.0);
    let mut host = Host::new(view());
    let slider = host.all(AccessibilityRole::Slider)[0];
    let at = Point::new(slider.left() + 20.0, slider.center().y);
    let held = host.finger(TouchPhase::Down, at);
    assert_eq!(value.get(), 0.5, "the value waits");
    let rest = host.finger(TouchPhase::Cancel, at);
    let grown = difference(&held, &rest).expect("a finger shows");
    assert!(grown.contains(slider.center()), "{grown:?}");
    follows_a_finger(|| Slider::new(state(0.5)).frame_width(200.0), |_| at);
}

#[test]
fn the_right_thumb_of_a_range_slider() {
    let view = || RangeSlider::new(state(0.2), state(0.8)).frame_width(240.0);
    for thumb in [0, 1] {
        let at = |host: &Host| host.all(AccessibilityRole::Slider)[thumb].center();
        let (rest, held) = follows_a_finger(view, at);
        let host = Host::new(view());
        let [this, other] = [
            at(&host),
            host.all(AccessibilityRole::Slider)[1 - thumb].center(),
        ];
        // The track between them gets darker, so look at the outer side.
        let outside = |thumb: Point, side: f32| {
            let grown = |at: &(usize, u32)| {
                let x = (at.0 as u32 % WIDTH) as f32;
                let y = (at.0 as u32 / WIDTH) as f32;
                (x - thumb.x) * side > 0.0
                    && (x - thumb.x).abs() < 20.0
                    && (y - thumb.y).abs() > 8.5
                    && (y - thumb.y).abs() < 11.0
            };
            let pixels = held.iter().copied().enumerate().filter(grown);
            pixels
                .filter(|(index, color)| rest[*index] != *color)
                .count()
        };
        let side = if thumb == 0 { -1.0 } else { 1.0 };
        assert!(outside(this, side) > 0, "thumb {thumb} grows");
        assert_eq!(outside(other, -side), 0, "the other one stays");
    }
}

#[test]
fn the_thumbs_of_a_color_picker() {
    let color = state(Color::rgb(90, 150, 200));
    let mut host = Host::new(ColorPicker::new(color.clone()).opacity(true));
    host.tap(Point::new(40.0, 32.0));
    let open = host.move_mouse(AWAY);
    let parts = host.all(AccessibilityRole::Slider);
    assert_eq!(parts.len(), 4, "saturation, brightness, hue, opacity");
    let before = color.get();
    for at in parts[1..].iter().map(Rect::center) {
        let held = host.finger(TouchPhase::Down, at);
        let grown = difference(&held, &open).expect("a finger shows");
        assert!(grown.size.width < 30.0 && grown.size.height < 30.0);
        assert_eq!(color.get(), before, "the value waits");
        let cancelled = host.finger(TouchPhase::Cancel, at);
        assert_eq!(difference(&cancelled, &open), None);
    }
}

#[derive(Clone, Copy)]
struct File(u32);

#[test]
fn a_title_and_an_edge_of_a_column() {
    let view = || {
        let column = |title: &str| {
            TableColumn::text(title, |file: &File| file.0.to_string())
                .sort_by_key(|file| file.0)
                .width(120.0)
        };
        let files = state(vec![File(1), File(2)]);
        Table::new(files, |file: &File| file.0, [column("One"), column("Two")]).frame(260.0, 160.0)
    };
    for x in [40.0, 140.0] {
        let at = Point::new(x, 30.0);
        let (_, held) = follows_a_finger(view, |_| at);
        looks_like_the_mouse(view(), &held, at);
    }
}

#[test]
fn a_button_of_a_swiped_row() {
    let ran = state(0);
    let row = Rectangle::new().fill(Color::rgb(40, 120, 200));
    let action = SwipeAction::new("Move", {
        let ran = ran.clone();
        move || ran.set(ran.get() + 1)
    });
    let view = (row.swipe_actions(SwipeActions::new().trailing([action]))).frame(260.0, 40.0);
    let at = Point::new(260.0, 40.0);
    let mut host = Host::new(view);
    let shut = host.rest();
    host.touch(TouchPhase::Down, Point::new(200.0, 40.0));
    for step in 1..=5 {
        let to = Point::new(200.0 - 14.0 * step as f32, 40.0);
        host.touch(TouchPhase::Move, to);
    }
    let open = host.finger(TouchPhase::Up, Point::new(130.0, 40.0));
    assert!(difference(&open, &shut).is_some());

    let held = host.finger(TouchPhase::Down, at);
    assert!(difference(&held, &open).is_some(), "a finger shows");
    let cancelled = host.finger(TouchPhase::Cancel, at);
    assert_eq!(difference(&cancelled, &open), None);
    // The same as with the mouse, which moves on to end it without a click.
    assert_eq!(difference(&host.press_mouse(at), &held), None);
    host.release_mouse(AWAY);
    host.move_mouse(AWAY);
    assert_eq!(ran.get(), 0);
    let tapped = host.tap(at);
    assert_eq!(ran.get(), 1);
    assert_eq!(difference(&tapped, &shut), None);
}

#[test]
fn an_item_of_the_plain_sidebar_and_bar() {
    use NavigationPresentation::{BottomBar, Sidebar};
    for (presentation, at) in [
        (Sidebar, Point::new(60.0, 75.0)),
        (BottomBar, Point::new(230.0, 270.0)),
    ] {
        let view = || {
            let page = |name: &'static str| NavigationLink::new(name, move || Text::new(name));
            NavigationView::new((page("One"), page("Two")))
                .sidebar_style(NavigationSidebarStyle::Simple)
                .sidebar_width(120.0)
                .minimum_content_size(Size::new(10.0, 10.0))
                .presentation(presentation)
                .frame(280.0, 260.0)
        };
        let (rest, held) = follows_a_finger(view, |_| at);
        let lit = difference(&held, &rest).unwrap();
        assert!(lit.contains(at) && lit.size.width > 100.0, "{lit:?}");
        // The mouse adds its light to that of the pointer.
        let mut mouse = Host::new(view());
        let hovered = mouse.move_mouse(at);
        let pressed = mouse.press_mouse(at);
        assert!(difference(&pressed, &hovered).is_some());
        mouse.move_mouse(AWAY);
        mouse.release_mouse(AWAY);
        assert_eq!(difference(&mouse.rest(), &rest), None);
    }
}

#[test]
fn the_divider_of_a_split_view() {
    let view = || {
        SplitView::new(Text::new("A"), Text::new("B"))
            .divider_thickness(4.0)
            .frame(280.0, 100.0)
    };
    let at = Point::new(160.0, 60.0);
    let mut host = Host::new(view());
    let rest = host.rest();
    let held = host.finger(TouchPhase::Down, at);
    assert!(difference(&held, &rest).is_some(), "a finger shows");
    let released = host.finger(TouchPhase::Up, at);
    assert_eq!(difference(&released, &rest), None, "it goes out");

    // The mouse is still there after the release.
    let hovered = host.move_mouse(at);
    assert_eq!(difference(&hovered, &held), None);
    host.press_mouse(at);
    let released = host.release_mouse(at);
    assert_eq!(difference(&released, &hovered), None, "still below it");
    let left = host.move_mouse(AWAY);
    assert_eq!(difference(&left, &rest), None);
}
