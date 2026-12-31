use super::*;
use crate::accessibility::AccessibilityRole;
use crate::color::Color;
use crate::event::{
    Event, FocusEvent, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, TouchChange,
    TouchFrame, TouchPhase,
};
use crate::pipeline::RenderingPipeline;
use crate::renderer::PresentedFrame;
use crate::state::{State, generate_state_id};
use crate::testing::layout_probe::LayoutProbe;
use crate::view::{View, ViewExt};
use crate::views::navigation::{
    NavigationLink, NavigationPresentation, NavigationSidebarStyle, NavigationView,
};
use crate::views::{
    Button, ChromeStyle, Rectangle, ScrollView, Spacer, TabBarPlacement, TabItem, TabView, VStack,
    Window,
};
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::Cell;

const WIDTH: usize = 400;
const HEIGHT: usize = 300;

struct Host {
    pipeline: RenderingPipeline,
    screen: Vec<u32>,
}

impl Host {
    fn new(content: impl View + Clone) -> Self {
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("Test", content)
                .decorated(false)
                .size(Size::new(WIDTH as f32, HEIGHT as f32))
                .create_element(),
        );
        pipeline.layout_initial();
        let mut host = Self {
            pipeline,
            screen: Vec::new(),
        };
        host.frame();
        host
    }

    fn snapshot(&mut self) -> Option<Vec<u32>> {
        let PresentedFrame::Cpu { buffer, .. } = self.pipeline.render_for_present().unwrap() else {
            return None;
        };
        Some(buffer.as_slice().to_vec())
    }

    /// Present, and check that partial repainting left nothing stale.
    fn frame(&mut self) {
        if let Some(screen) = self.snapshot() {
            self.screen = screen;
        }
        self.pipeline.request_redraw();
        let full = self.snapshot().expect("a requested redraw presents");
        let stale = (0..full.len())
            .filter(|index| full[*index] != self.screen[*index])
            .count();
        assert_eq!(stale, 0, "stale pixels");
    }

    fn run(&mut self, frames: usize) {
        for _ in 0..frames {
            self.pipeline.advance_visual_animations(ms(16));
            self.frame();
        }
    }

    fn settle(&mut self) {
        self.frame();
        for _ in 0..12 {
            for _ in 0..6 {
                self.pipeline.advance_visual_animations(ms(16));
            }
            self.frame();
        }
        assert!(!self.pipeline.has_visual_animation(), "still moving");
    }

    fn is_moving(&self) -> bool {
        self.pipeline.has_visual_animation()
    }

    fn mouse(&mut self, event: MouseEvent) {
        self.pipeline.handle_event(&Event::Mouse(event));
    }

    fn move_to(&mut self, x: f32, y: f32) {
        self.mouse(MouseEvent::Moved { x, y });
    }

    fn down(&mut self, x: f32, y: f32) {
        self.move_to(x, y);
        self.mouse(MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x,
            y,
            click_count: 1,
        });
    }

    fn up(&mut self, x: f32, y: f32) {
        self.mouse(MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            x,
            y,
            click_count: 1,
        });
    }

    fn touch(&mut self, phase: TouchPhase, x: f32, y: f32) {
        static SERIAL: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(1);
        let serial = SERIAL.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        self.pipeline.handle_event(&Event::TouchFrame(TouchFrame {
            seat_id: 1,
            serial: serial as _,
            time_ns: serial * 16_000_000,
            changes: alloc::vec![TouchChange {
                seat_id: 1,
                serial: serial as _,
                time_ns: serial * 16_000_000,
                id: 5,
                phase,
                x,
                y,
                pressure: None,
                touch_major: None,
            }],
        }));
    }

    /// The middle of what has this name.
    fn center(&self, role: AccessibilityRole, label: &str) -> (f32, f32) {
        let tree = self.pipeline.accessibility_tree();
        let node = tree
            .nodes
            .iter()
            .find(|node| node.properties.role == role && node.properties.label == label)
            .unwrap_or_else(|| panic!("no {label:?}"));
        let center = node.bounds.center();
        (center.x, center.y)
    }

    fn tab(&self, label: &str) -> (f32, f32) {
        self.center(AccessibilityRole::Tab, label)
    }

    /// The box around all pixels that differ from an earlier screen.
    fn changed_since(&self, earlier: &[u32]) -> Option<(usize, usize, usize, usize)> {
        let mut found: Option<(usize, usize, usize, usize)> = None;
        for (index, _) in (self.screen.iter().zip(earlier).enumerate()).filter(|(_, (a, b))| a != b)
        {
            let (x, y) = (index % WIDTH, index / WIDTH);
            let (left, top, right, bottom) = found.unwrap_or((x, y, x, y));
            found = Some((left.min(x), top.min(y), right.max(x), bottom.max(y)));
        }
        found
    }
}

fn buttons(
    clicks: &Rc<Cell<usize>>,
    layouts: &Rc<Cell<usize>>,
    enabled: bool,
) -> impl View + Clone {
    let clicks = clicks.clone();
    VStack::new((
        Spacer::new().frame(10.0, 100.0),
        Button::new("Press")
            .background_color(Color::rgb(40, 90, 220))
            .enabled(enabled)
            .on_click(move || clicks.set(clicks.get() + 1))
            .frame(100.0, 40.0),
        LayoutProbe(layouts.clone()),
        Spacer::new(),
    ))
    .padding(20.0)
}

#[test]
fn a_held_button_grows_within_its_damage_and_returns_to_rest() {
    let (clicks, layouts) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let mut host = Host::new(buttons(&clicks, &layouts, true));
    let (x, y) = host.center(AccessibilityRole::Button, "Press");
    host.move_to(x, y);
    host.settle();
    let rest = host.screen.clone();
    let before = layouts.get();
    host.down(x, y);
    assert!(host.is_moving());
    host.run(40);
    assert!(!host.is_moving(), "a held button needs no frames");
    let (left, top, right, bottom) = host.changed_since(&rest).expect("it looks pressed");
    let bounds = host.pipeline.accessibility_tree();
    let bounds = bounds
        .nodes
        .iter()
        .find(|node| node.properties.label == "Press")
        .unwrap()
        .bounds;
    assert_eq!(bounds.size, Size::new(100.0, 40.0), "its place stays");
    let grown = (left, top, right, bottom);
    assert!(
        (left as f32) < bounds.left() - 1.0 && (right as f32) > bounds.right(),
        "{grown:?} {bounds:?}"
    );
    assert!(
        (top as f32) < bounds.top() - 1.0 && (bottom as f32) > bounds.bottom(),
        "{grown:?} {bounds:?}"
    );
    assert!((left as f32) > bounds.left() - 10.0, "only a little");

    host.up(x, y);
    assert_eq!(clicks.get(), 1, "the click does not wait");
    host.settle();
    assert_eq!(host.screen, rest);
    assert_eq!(layouts.get(), before, "nothing was laid out again");
}

#[test]
fn leaving_a_button_relaxes_it_without_a_click() {
    let (clicks, layouts) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let mut host = Host::new(buttons(&clicks, &layouts, true));
    let rest = host.screen.clone();
    let (x, y) = host.center(AccessibilityRole::Button, "Press");
    host.down(x, y);
    host.run(10);
    host.move_to(5.0, 5.0);
    host.settle();
    assert_eq!(host.screen, rest);
    host.up(5.0, 5.0);
    assert_eq!(clicks.get(), 0);
}

#[test]
fn a_disabled_button_does_not_react() {
    let (clicks, layouts) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let mut host = Host::new(buttons(&clicks, &layouts, false));
    let rest = host.screen.clone();
    let (x, y) = host.center(AccessibilityRole::Button, "Press");
    host.down(x, y);
    assert!(!host.is_moving());
    host.frame();
    assert_eq!(host.screen, rest);
}

#[test]
fn the_keyboard_shows_the_reaction_as_well() {
    let (clicks, layouts) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let mut host = Host::new(buttons(&clicks, &layouts, true));
    let modifiers = KeyModifiers::empty();
    let key = |host: &mut Host, event| host.pipeline.handle_event(&Event::Keyboard(event));
    let tab = KeyCode::Tab;
    key(
        &mut host,
        KeyEvent::Pressed {
            keycode: tab,
            modifiers,
        },
    );
    host.settle();
    let keycode = KeyCode::Space;
    key(&mut host, KeyEvent::Pressed { keycode, modifiers });
    assert!(host.is_moving());
    host.run(5);
    key(&mut host, KeyEvent::Released { keycode, modifiers });
    assert_eq!(clicks.get(), 1);
    host.settle();
}

fn striped() -> impl View + Clone {
    VStack::new((
        Rectangle::new()
            .fill(Color::rgb(230, 120, 60))
            .frame(300.0, 100.0),
        Rectangle::new()
            .fill(Color::rgb(60, 160, 200))
            .frame(300.0, 100.0),
    ))
}

/// A navigation with a bar at the bottom or at the side, or a tab view.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Bar {
    Bottom,
    Side,
    Tabs,
}

fn bar(kind: Bar, start: usize) -> (Host, State<usize>) {
    if kind == Bar::Tabs {
        let tab = |name: &str| TabItem::new(String::from(name), striped);
        let tabs = alloc::vec![tab("One"), tab("Second"), tab("Three")];
        let selected = State::new(generate_state_id(), start);
        let view = TabView::with_selected_index(tabs, selected.clone());
        return (Host::new(view), selected);
    }
    let presentation = if kind == Bar::Bottom {
        NavigationPresentation::BottomBar
    } else {
        NavigationPresentation::Sidebar
    };
    let link = |name: &'static str| NavigationLink::new(name, striped);
    let view = NavigationView::new([link("One"), link("Second"), link("Three")])
        .presentation(presentation);
    let selected = view.selected_index_state().clone();
    selected.set(start);
    (Host::new(view), selected)
}

#[test]
fn dragging_along_a_bar_selects_on_release() {
    for kind in [Bar::Bottom, Bar::Tabs] {
        let (mut host, selected) = bar(kind, 0);
        let (one, third) = (host.tab("One"), host.tab("Three"));
        host.down(one.0, one.1);
        host.run(8);
        for step in 1..=10 {
            host.move_to(one.0 + (third.0 - one.0) * step as f32 / 10.0, one.1);
            host.run(1);
        }
        assert_eq!(selected.get(), 0, "{kind:?}: nothing is chosen yet");
        host.run(60);
        assert!(!host.is_moving(), "{kind:?}: a held lens needs no frames");
        host.up(third.0, third.1);
        assert_eq!(selected.get(), 2, "{kind:?}");
        host.settle();

        // It ends as if the last tab had been selected from the start.
        let (mut fresh, _) = bar(kind, 2);
        fresh.move_to(third.0, third.1);
        fresh.settle();
        assert!(host.screen == fresh.screen, "{kind:?}: a trace is left");
    }
}

#[test]
fn a_sidebar_press_that_is_cancelled_beside_it_selects_nothing() {
    let (mut host, selected) = floating(0);
    host.settle();
    let rest = host.screen.clone();
    let (one, second) = (host.tab("One"), host.tab("Second"));
    host.down(one.0, one.1);
    host.run(5);
    host.move_to(second.0, second.1);
    host.run(5);
    host.move_to(390.0, 150.0);
    host.settle();
    assert!(host.changed_since(&rest).is_some(), "it is still held");
    host.pipeline.handle_event(&Event::Focus(FocusEvent::Lost));
    host.settle();
    assert_eq!(host.changed_since(&rest), None);
    assert_eq!(selected.get(), 0);
}

#[test]
fn a_held_lens_follows_beside_its_bar_like_a_slider() {
    for kind in [Bar::Bottom, Bar::Tabs] {
        for by_touch in [false, true] {
            let go = |host: &mut Host, phase, (x, y): (f32, f32)| match (by_touch, phase) {
                (true, _) => host.touch(phase, x, y),
                (false, TouchPhase::Down) => host.down(x, y),
                (false, TouchPhase::Move) => host.move_to(x, y),
                (false, _) => host.up(x, y),
            };
            let (mut host, selected) = bar(kind, 0);
            let (one, second) = (host.tab("One"), host.tab("Second"));
            let (third, middle) = (host.tab("Three"), HEIGHT as f32 / 2.0);
            go(&mut host, TouchPhase::Down, one);
            for step in 1..=5 {
                // Exactly where the second one is, in the end.
                let part = step as f32 / 5.0;
                let x = one.0 * (1.0 - part) + second.0 * part;
                go(&mut host, TouchPhase::Move, (x, one.1));
                host.run(1);
            }
            host.run(60);
            let on_the_bar = host.screen.clone();
            // Over the page, where the same place along the bar counts.
            go(&mut host, TouchPhase::Move, (second.0, middle));
            host.run(60);
            let shown = host.changed_since(&on_the_bar);
            if by_touch {
                assert_eq!(shown, None, "{kind:?}: the lens stays");
            }
            go(&mut host, TouchPhase::Move, (third.0, middle));
            host.run(3);
            assert!(host.is_moving(), "{kind:?} touch: {by_touch}: and goes on");
            // Beyond the end it is the last one.
            go(&mut host, TouchPhase::Move, (WIDTH as f32 + 60.0, middle));
            host.run(60);
            assert_eq!(selected.get(), 0, "{kind:?}: nothing is chosen yet");
            go(&mut host, TouchPhase::Up, (WIDTH as f32 + 60.0, middle));
            assert_eq!(selected.get(), 2, "{kind:?} touch: {by_touch}");
            host.settle();
        }
    }
}

#[test]
fn a_finger_drags_the_lens_and_a_cancelled_touch_drops_it() {
    for kind in [Bar::Bottom, Bar::Tabs] {
        for end in [TouchPhase::Up, TouchPhase::Cancel] {
            let (mut host, selected) = bar(kind, 0);
            let (one, second) = (host.tab("One"), host.tab("Second"));
            host.touch(TouchPhase::Down, one.0, one.1);
            assert!(host.is_moving(), "{kind:?}");
            host.run(3);
            for step in 1..=5 {
                let x = one.0 + (second.0 - one.0) * step as f32 / 5.0;
                host.touch(TouchPhase::Move, x, one.1);
                host.run(1);
            }
            host.touch(end, second.0, second.1);
            let expected = usize::from(end == TouchPhase::Up);
            assert_eq!(selected.get(), expected, "{kind:?} {end:?}");
            host.settle();
        }
    }
}

#[test]
fn a_tap_and_a_change_from_elsewhere_slide_the_selection() {
    for kind in [Bar::Bottom, Bar::Side, Bar::Tabs] {
        let (mut host, selected) = bar(kind, 0);
        host.settle();
        let second = host.tab("Second");
        host.down(second.0, second.1);
        host.up(second.0, second.1);
        assert_eq!(selected.get(), 1, "{kind:?}");
        host.frame();
        assert!(host.is_moving(), "{kind:?}");
        host.settle();

        host.move_to(390.0, 150.0);
        host.settle();
        selected.set(2);
        host.frame();
        assert!(host.is_moving(), "{kind:?}");
        host.settle();
        crate::animation::without_animation(|| selected.set(0));
        host.frame();
        assert!(!host.is_moving(), "{kind:?}");
    }
}

#[test]
fn a_press_only_lights_a_button_where_motion_is_reduced() {
    crate::update_system_preferences(|preferences| preferences.reduces_motion = Some(true));
    let (clicks, layouts) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let mut host = Host::new(buttons(&clicks, &layouts, true));
    let (x, y) = host.center(AccessibilityRole::Button, "Press");
    host.move_to(x, y);
    host.settle();
    let rest = host.screen.clone();
    host.down(x, y);
    host.run(4);
    assert!(!host.is_moving());
    let (left, top, right, bottom) = host.changed_since(&rest).expect("it is lit");
    let tree = host.pipeline.accessibility_tree();
    let mut nodes = tree.nodes.iter();
    let button = nodes.find(|node| node.properties.label == "Press").unwrap();
    let bounds = button.bounds;
    // Its contact shadow reaches a little beyond it, mostly below.
    let place = Rect::from_xywh(
        bounds.left() - 1.0,
        bounds.top() - 1.0,
        bounds.size.width + 2.0,
        bounds.size.height + 3.0,
    );
    let changed = (left, top, right, bottom);
    assert!(
        left as f32 >= place.left() && (right as f32) < place.right(),
        "it does not grow: {changed:?} {bounds:?}"
    );
    assert!(
        top as f32 >= place.top() && (bottom as f32) < place.bottom(),
        "it does not grow: {changed:?} {bounds:?}"
    );
    host.up(x, y);
    assert_eq!(clicks.get(), 1);
    host.run(8);
    assert!(host.is_moving(), "the light fades");
    host.settle();
    assert_eq!(host.screen, rest);
}

#[test]
fn a_bar_without_motion_still_selects_what_is_dragged_to() {
    crate::update_system_preferences(|preferences| preferences.reduces_motion = Some(true));
    for kind in [Bar::Tabs, Bar::Bottom] {
        let (mut host, selected) = bar(kind, 0);
        selected.set(1);
        host.frame();
        assert!(!host.is_moving(), "the mark is there at once");
        selected.set(0);
        host.frame();
        let (x, y) = host.tab("One");
        let (to, _) = host.tab("Three");
        host.down(x, y);
        for step in 1..=4 {
            host.move_to(x + (to - x) * step as f32 / 4.0, y);
            host.frame();
            assert!(!host.is_moving());
        }
        host.up(to, y);
        assert_eq!(selected.get(), 2);
    }
}

#[test]
fn the_color_of_a_released_lens_melts_into_the_resting_mark() {
    for kind in [Bar::Bottom, Bar::Tabs] {
        let (mut host, _) = bar(kind, 0);
        let one = host.tab("One");
        // Below the label, inside the mark.
        let at = (one.1 + 9.0) as usize * WIDTH + one.0 as usize;
        let color = |host: &Host| {
            let pixel = host.screen[at].to_le_bytes();
            [pixel[0] as i32, pixel[1] as i32, pixel[2] as i32]
        };
        let apart = |a: [i32; 3], b: [i32; 3]| (0..3).map(|c| (a[c] - b[c]).abs()).max().unwrap();
        host.down(one.0, one.1);
        host.run(40);
        let held = color(&host);
        host.up(one.0, one.1);
        let mut colors = Vec::from([held]);
        for _ in 0..60 {
            if !host.is_moving() {
                break;
            }
            host.run(1);
            colors.push(color(&host));
        }
        assert!(!host.is_moving(), "{kind:?}");
        let rest = *colors.last().unwrap();
        let whole = colors
            .iter()
            .map(|color| apart(*color, rest))
            .max()
            .unwrap();
        assert!(whole >= 20, "{kind:?}: {colors:?}");
        let steps = colors.windows(2).map(|pair| apart(pair[0], pair[1]));
        let largest = steps.max().unwrap();
        assert!(largest * 3 <= whole, "{kind:?}: {colors:?}");
        // The last frame of the motion is not another color than the rest.
        let last = apart(colors[colors.len() - 2], rest);
        assert!(last <= 2, "{kind:?}: {colors:?}");
    }
}

/// A tab view of 300 x 100 with an opaque page, 40 below and beside the edges.
fn tab_view(placement: TabBarPlacement, style: ChromeStyle, start: usize) -> (Host, State<usize>) {
    let page = || Rectangle::new().fill(Color::rgb(60, 160, 200));
    let tab = |name: &str| TabItem::new(String::from(name), page);
    let tabs = alloc::vec![tab("One"), tab("Second"), tab("Three")];
    let selected = State::new(generate_state_id(), start);
    let view = TabView::with_selected_index(tabs, selected.clone())
        .chrome_style(style)
        .tab_bar_placement(placement)
        .frame(300.0, 100.0);
    // Of exactly its size, at the top of a page that scrolls.
    let page = VStack::new((view, Spacer::new().frame(300.0, 400.0))).padding(40.0);
    (Host::new(ScrollView::new(page)), selected)
}

fn tab_bar(host: &Host) -> Rect {
    let tree = host.pipeline.accessibility_tree();
    let mut nodes = tree.nodes.iter();
    nodes
        .find(|node| node.properties.role == AccessibilityRole::TabList)
        .unwrap()
        .bounds
}

#[test]
fn the_lens_of_a_tab_rises_out_of_its_bar_above_an_opaque_page() {
    for placement in [TabBarPlacement::Top, TabBarPlacement::Bottom] {
        let (mut host, selected) = tab_view(placement, ChromeStyle::BubbleGlass, 0);
        host.settle();
        let bar = tab_bar(&host);
        for (index, label) in ["One", "Second", "Three"].into_iter().enumerate() {
            let what = alloc::format!("{placement:?} {label}");
            let (x, y) = host.tab(label);
            host.move_to(x, y);
            crate::animation::without_animation(|| selected.set(index));
            host.settle();
            let rest = host.screen.clone();
            host.down(x, y);
            // Every frame checks that its damage covers all that changes.
            host.run(60);
            assert!(!host.is_moving(), "{what}: a held lens needs no frames");
            let (left, top, right, bottom) = host.changed_since(&rest).unwrap();
            let above = bar.top() - top as f32;
            let below = bottom as f32 + 1.0 - bar.bottom();
            assert!((4.0..=14.0).contains(&above), "{what}: {above}");
            assert!((10.0..=26.0).contains(&below), "{what}: {below}");

            // Its face is as high beyond the bar on both sides, whatever is
            // there, and so not only a shadow.
            let at = |y: f32| y as usize * WIDTH + x as usize;
            for y in [bar.top() - 3.0, bar.bottom() + 2.0] {
                let colors = [&host.screen, &rest].map(|screen| screen[at(y)].to_le_bytes());
                let apart = (0..3).map(|c| colors[0][c].abs_diff(colors[1][c])).max();
                assert!(apart.unwrap() >= 12, "{what}: nothing at {y} {colors:?}");
            }
            // And it goes around the ends of the bar.
            if index == 0 {
                assert!((left as f32) < bar.left() - 3.0, "{what}: {left} {bar:?}");
            }
            if index == 2 {
                let right = right as f32;
                assert!(right > bar.right() + 2.0, "{what}: {right} {bar:?}");
            }

            // It is only seen there. Nothing can be hit beyond the bar.
            assert_eq!(tab_bar(&host), bar);
            host.up(x, y);
            host.settle();
            assert!(host.screen == rest, "{what}: a trace is left");
            let beyond = [bar.top() - 2.0, bar.bottom() + 2.0];
            for y in beyond {
                host.down(x, y);
                assert!(!host.is_moving(), "{what}: pressed at {y}");
                host.up(x, y);
            }
        }
    }
}

#[test]
fn a_dragged_lens_leaves_nothing_beside_its_bar() {
    for placement in [TabBarPlacement::Top, TabBarPlacement::Bottom] {
        let (mut host, selected) = tab_view(placement, ChromeStyle::BubbleGlass, 0);
        let (one, third) = (host.tab("One"), host.tab("Three"));
        host.down(one.0, one.1);
        host.run(4);
        for step in 1..=12 {
            host.move_to(one.0 + (third.0 - one.0) * step as f32 / 12.0, one.1);
            host.run(1);
        }
        host.up(third.0, third.1);
        assert_eq!(selected.get(), 2);
        host.settle();
        let (mut fresh, _) = tab_view(placement, ChromeStyle::BubbleGlass, 2);
        fresh.move_to(third.0, third.1);
        fresh.settle();
        assert!(
            host.screen == fresh.screen,
            "{placement:?}: a trace is left"
        );

        // The lens is on the screen when its tabs stop moving at once.
        host.down(third.0, third.1);
        host.run(20);
        host.up(third.0, third.1);
        crate::animation::without_animation(|| selected.set(0));
        host.settle();
        let (mut fresh, _) = tab_view(placement, ChromeStyle::BubbleGlass, 0);
        fresh.move_to(third.0, third.1);
        fresh.settle();
        assert!(
            host.screen == fresh.screen,
            "{placement:?}: a trace is left"
        );
    }
}

#[test]
fn only_a_glass_lens_leaves_the_tab_bar() {
    let (mut host, _) = tab_view(TabBarPlacement::Top, ChromeStyle::Simple, 0);
    host.settle();
    let (bar, rest) = (tab_bar(&host), host.screen.clone());
    let (x, y) = host.tab("Second");
    host.down(x, y);
    host.run(60);
    let (_, top, _, bottom) = host.changed_since(&rest).unwrap();
    assert!(top as f32 >= bar.top(), "{top} {bar:?}");
    assert!((bottom as f32) < bar.bottom(), "{bottom} {bar:?}");
}

/// The panel of the sidebar below, in a window that is not decorated.
const PANEL: (f32, f32) = (8.0, 158.0);

fn sidebar(style: NavigationSidebarStyle, start: usize) -> (Host, State<usize>) {
    let link = |name: &'static str| NavigationLink::new(name, striped).badge(3);
    let names = ["One", "Second", "Three", "Fourth", "Fifth"];
    let view = NavigationView::new(names.map(link))
        .presentation(NavigationPresentation::Sidebar)
        .sidebar_style(style)
        .sidebar_width(PANEL.1 - PANEL.0);
    let selected = view.selected_index_state().clone();
    selected.set(start);
    (Host::new(view), selected)
}

fn floating(start: usize) -> (Host, State<usize>) {
    sidebar(NavigationSidebarStyle::Floating, start)
}

#[test]
fn a_sidebar_lens_is_whole_and_damages_only_what_it_reaches() {
    let (mut host, _) = floating(1);
    let (x, y) = host.tab("Second");
    host.move_to(x, y);
    host.settle();
    let rest = host.screen.clone();
    host.down(x, y);
    // Each frame checks for stale pixels as well.
    host.run(60);
    assert!(!host.is_moving(), "a held lens needs no frames");
    let changed = host.changed_since(&rest).expect("it is lifted");
    let (_, top, right, bottom) = changed;
    // The panel stays, and only the shadow may leave it.
    assert!(top > 20 && bottom < 110, "{changed:?}");
    assert!((right as f32) < PANEL.1 + 24.0, "{changed:?}");

    // Sliding to the next row and back to rest presents a part only.
    host.up(x, y);
    host.settle();
    assert!(host.screen == rest, "a trace is left");
    host.down(x, y);
    host.run(5);
    host.pipeline.advance_visual_animations(ms(16));
    let PresentedFrame::Cpu { damage, .. } = host.pipeline.render_for_present().unwrap() else {
        panic!("nothing was presented");
    };
    let right = (damage.expect("a part").iter())
        .map(|damage| damage.0 + damage.2)
        .max()
        .unwrap();
    assert!(
        right as f32 > PANEL.1 && (right as f32) < PANEL.1 + 32.0,
        "{right}"
    );
}

#[test]
fn a_sidebar_at_rest_costs_nothing_and_returns_there_from_every_way_out() {
    let (mut host, selected) = floating(0);
    host.settle();
    assert!(!host.is_moving());
    let (one, second, last) = (host.tab("One"), host.tab("Second"), host.tab("Fifth"));
    for to in [second, last, one] {
        host.down(to.0, to.1);
        host.run(3);
        host.up(to.0, to.1);
        host.settle();
        let (mut fresh, _) = floating(selected.get());
        fresh.move_to(to.0, to.1);
        fresh.settle();
        assert!(host.screen == fresh.screen, "a trace is left");
    }
    // Chosen by a key or by the application, near and far.
    for to in [1, 4, 3, 0] {
        selected.set(to);
        host.frame();
        assert!(host.is_moving());
        host.settle();
    }
    // A click below the rows lifts nothing.
    host.move_to(one.0, 260.0);
    host.settle();
    host.down(one.0, 260.0);
    assert!(!host.is_moving());
    host.up(one.0, 260.0);
    assert_eq!(selected.get(), 0);
}

#[test]
fn a_sidebar_lens_is_dragged_along_the_column() {
    for by_touch in [false, true] {
        let go = |host: &mut Host, phase, (x, y): (f32, f32)| match (by_touch, phase) {
            (true, _) => host.touch(phase, x, y),
            (false, TouchPhase::Down) => host.down(x, y),
            (false, TouchPhase::Move) => host.move_to(x, y),
            (false, _) => host.up(x, y),
        };
        let what = alloc::format!("touch: {by_touch}");
        let (mut host, selected) = floating(0);
        let (one, fourth) = (host.tab("One"), host.tab("Fourth"));
        go(&mut host, TouchPhase::Down, one);
        assert!(host.is_moving(), "{what}: it answers at once");
        for step in 1..=10 {
            let y = one.1 + (fourth.1 - one.1) * step as f32 / 10.0;
            go(&mut host, TouchPhase::Move, (one.0, y));
            host.run(1);
        }
        assert_eq!(selected.get(), 0, "{what}: nothing is chosen yet");
        // Beside the sidebar only the place along it counts.
        let beside = (380.0, fourth.1);
        go(&mut host, TouchPhase::Move, beside);
        host.run(60);
        assert!(!host.is_moving(), "{what}");
        go(&mut host, TouchPhase::Up, beside);
        assert_eq!(selected.get(), 3, "{what}");
        host.settle();

        // A tap chooses the item below it.
        let three = host.tab("Three");
        go(&mut host, TouchPhase::Down, three);
        host.run(2);
        go(&mut host, TouchPhase::Up, three);
        assert_eq!(selected.get(), 2, "{what}");
        host.settle();
    }
}

#[test]
fn a_cancelled_touch_drops_the_sidebar_lens() {
    let (mut host, selected) = floating(0);
    host.settle();
    let rest = host.screen.clone();
    let second = host.tab("Second");
    host.touch(TouchPhase::Down, second.0, second.1);
    host.run(10);
    host.touch(TouchPhase::Cancel, second.0, second.1);
    host.settle();
    assert_eq!(selected.get(), 0);
    assert!(host.screen == rest, "a trace is left");
}

#[test]
fn a_touch_that_slips_to_the_next_row_chooses_that() {
    for frames in [2, 60] {
        let (mut host, selected) = floating(0);
        host.settle();
        let (x, y) = host.tab("Second");
        // Too short for a drag, but across the gap between two rows.
        host.touch(TouchPhase::Down, x, y + 17.0);
        for _ in 0..frames {
            host.run(1);
            host.touch(TouchPhase::Move, x, y + 17.0);
        }
        host.touch(TouchPhase::Up, x, y + 23.0);
        host.settle();
        assert_eq!(selected.get(), 2, "after {frames} frames");
        let (mut fresh, _) = floating(2);
        fresh.settle();
        assert!(host.screen == fresh.screen, "a trace is left");
    }
}

#[test]
fn a_sidebar_that_loses_the_focus_lights_the_row_below_the_pointer() {
    let (mut host, selected) = floating(0);
    let (second, fourth) = (host.tab("Second"), host.tab("Fourth"));
    host.move_to(fourth.0, fourth.1);
    host.settle();
    let rest = host.screen.clone();
    host.down(second.0, second.1);
    host.run(4);
    host.move_to(fourth.0, fourth.1);
    host.settle();
    assert!(host.screen != rest, "the lens is there");
    host.pipeline.handle_event(&Event::Focus(FocusEvent::Lost));
    host.settle();
    assert!(host.screen == rest);
    // The press is over, so nothing is lifted any more.
    host.move_to(second.0, second.1);
    assert!(!host.is_moving());
    assert_eq!(selected.get(), 0);
}

#[test]
fn a_sidebar_press_that_ends_outside_is_over() {
    let (mut host, selected) = floating(0);
    let second = host.tab("Second");
    host.down(second.0, second.1);
    host.run(4);
    host.move_to(390.0, second.1);
    host.up(390.0, second.1);
    host.settle();
    assert_eq!(selected.get(), 1);
    host.move_to(second.0, second.1);
    assert!(!host.is_moving(), "no button is down");
}

#[test]
fn a_sidebar_lens_slides_to_a_near_row_and_melts_there() {
    let (mut host, selected) = floating(0);
    host.settle();
    selected.set(1);
    host.frame();
    let rest = host.screen.clone();
    host.run(6);
    let (_, top, _, bottom) = host.changed_since(&rest).expect("it is on its way");
    assert!(bottom > top + 36, "it is higher than a row: {top} {bottom}");
    host.settle();
    let (mut fresh, _) = floating(1);
    fresh.settle();
    assert!(host.screen == fresh.screen);
    // While it is held it stays under the pointer, also between two rows.
    let (third, fourth) = (host.tab("Three"), host.tab("Fourth"));
    host.down(third.0, third.1);
    host.run(10);
    let middle = (third.1 + fourth.1) * 0.5;
    host.move_to(third.0, middle);
    host.settle();
    let (_, top, _, bottom) = host.changed_since(&fresh.screen).expect("it is held");
    assert!((top as f32) < middle && bottom as f32 > middle);
    assert_eq!(selected.get(), 1, "nothing is chosen yet");
    host.move_to(fourth.0, fourth.1);
    host.run(10);
    host.up(fourth.0, fourth.1);
    assert_eq!(selected.get(), 3);
    host.settle();
    let (mut fresh, _) = floating(3);
    fresh.move_to(fourth.0, fourth.1);
    fresh.settle();
    assert!(host.screen == fresh.screen, "a trace is left");
}

#[test]
fn a_sidebar_without_motion_lights_the_row_and_selects() {
    crate::update_system_preferences(|preferences| preferences.reduces_motion = Some(true));
    let (mut host, selected) = floating(0);
    let (one, second) = (host.tab("One"), host.tab("Second"));
    host.move_to(second.0, second.1);
    host.settle();
    let rest = host.screen.clone();
    host.down(second.0, second.1);
    assert!(!host.is_moving(), "nothing moves");
    let partial = host.snapshot().expect("the light shows at once");
    host.screen = partial;
    let (left, top, right, bottom) = host.changed_since(&rest).expect("it is lit");
    assert!(left >= 16 && right < 150, "only the row");
    assert!(top >= 56 && bottom < 92 + 4, "{top} {bottom}");
    host.up(second.0, second.1);
    assert_eq!(selected.get(), 1);
    host.settle();
    // It can still be dragged to choose.
    host.down(second.0, second.1);
    host.move_to(one.0, one.1);
    host.frame();
    host.up(one.0, one.1);
    assert_eq!(selected.get(), 0);
    host.settle();
    selected.set(3);
    host.frame();
    assert!(!host.is_moving(), "the mark is there at once");
}

#[test]
fn the_simple_sidebar_has_no_lens() {
    let (mut host, selected) = sidebar(NavigationSidebarStyle::Simple, 0);
    let (one, third) = (host.tab("One"), host.tab("Three"));
    host.move_to(one.0, one.1);
    host.settle();
    let rest = host.screen.clone();
    host.down(one.0, one.1);
    assert!(!host.is_moving(), "a press is a light");
    host.screen = host.snapshot().expect("it shows at once");
    let (_, top, _, bottom) = host.changed_since(&rest).expect("the row is lit");
    let height = (bottom - top) as f32;
    assert!(
        (one.1 - top as f32) < height && height <= 44.0,
        "only the row"
    );
    host.move_to(390.0, third.1);
    host.up(390.0, third.1);
    assert_eq!(selected.get(), 0);
    host.down(third.0, third.1);
    host.up(third.0, third.1);
    assert_eq!(selected.get(), 2);
    host.settle();
    let (mut fresh, _) = sidebar(NavigationSidebarStyle::Simple, 2);
    fresh.move_to(third.0, third.1);
    fresh.settle();
    assert!(host.screen == fresh.screen, "a trace is left");
}

#[test]
fn a_short_window_does_not_throw_the_sidebar_lens_out_of_the_panel() {
    let link = |index: usize| NavigationLink::new(alloc::format!("Item {index}"), striped);
    let view = NavigationView::new(core::array::from_fn::<_, 12, _>(link))
        .presentation(NavigationPresentation::Sidebar)
        .sidebar_width(PANEL.1 - PANEL.0);
    let selected = view.selected_index_state().clone();
    let mut host = Host::new(view);
    host.settle();
    // The last one is below the window.
    selected.set(10);
    host.frame();
    host.run(4);
    selected.set(11);
    host.frame();
    let before = host.screen.clone();
    host.run(4);
    assert_eq!(host.changed_since(&before), None);
    host.settle();
    // And dragging to the end chooses the last that can be seen.
    let first = host.tab("Item 0");
    host.down(first.0, first.1);
    host.move_to(first.0, 299.0);
    host.run(4);
    host.up(first.0, 299.0);
    assert_eq!(selected.get(), 6);
    host.settle();
}

/// A sidebar with rows that change their names, or go, in later steps.
#[derive(Clone)]
struct Changing {
    key: usize,
    step: State<usize>,
}

impl View for Changing {
    fn create_element(&self) -> Box<dyn crate::element::Element> {
        fn sidebar<const N: usize>(key: usize, names: [&'static str; N]) -> Box<dyn View> {
            let links = names.map(|name| NavigationLink::new(name, striped));
            let view = NavigationView::new_with_state_key(links, key)
                .presentation(NavigationPresentation::Sidebar)
                .sidebar_width(PANEL.1 - PANEL.0);
            Box::new(view)
        }
        Box::new(crate::element::ComponentElement::new_with_builder(
            self.clone(),
            |view: &Changing| match view.step.get() {
                0 => sidebar(view.key, ["One", "Second", "Three"]),
                1 => sidebar(view.key, ["One", "Second, new", "Three"]),
                _ => sidebar(view.key, ["One"]),
            },
        ))
    }

    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        alloc::vec![&self.step]
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

#[test]
fn rows_of_a_sidebar_can_change_while_one_is_held() {
    for (key, by_touch) in [(990_001, false), (990_002, true)] {
        let selected = NavigationView::new_with_state_key((), key)
            .selected_index_state()
            .clone();
        let step = State::new(generate_state_id(), 0);
        let mut host = Host::new(Changing {
            key,
            step: step.clone(),
        });
        host.settle();
        let (x, y) = host.tab("Second");
        let press = |host: &mut Host| match by_touch {
            true => host.touch(TouchPhase::Down, x, y),
            false => host.down(x, y),
        };
        let release = |host: &mut Host| match by_touch {
            true => host.touch(TouchPhase::Up, x, y),
            false => host.up(x, y),
        };
        press(&mut host);
        host.run(6);
        step.set(1);
        host.run(20);
        release(&mut host);
        host.settle();
        assert_eq!(selected.get(), 1, "a new name is still the same row");

        // Its row goes, and with it the lens.
        selected.set(0);
        host.settle();
        press(&mut host);
        host.run(6);
        step.set(2);
        host.run(20);
        release(&mut host);
        host.settle();
        assert_eq!(selected.get(), 0, "there is nothing to choose");
        let mut fresh = Host::new(Changing { key, step });
        if !by_touch {
            fresh.move_to(x, y);
        }
        fresh.settle();
        assert!(host.screen == fresh.screen, "a trace is left");
    }
}

#[test]
fn a_dark_sidebar_leaves_no_trace_of_its_lens() {
    use crate::color::ColorScheme;
    let links = ["One", "Second", "Three"].map(|name| NavigationLink::new(name, striped));
    let view = NavigationView::new(links)
        .presentation(NavigationPresentation::Sidebar)
        .sidebar_width(PANEL.1 - PANEL.0);
    let selected = view.selected_index_state().clone();
    let mut host = Host::new(view.color_scheme(ColorScheme::Dark));
    let (one, second) = (host.tab("One"), host.tab("Second"));
    host.move_to(one.0, one.1);
    host.settle();
    let rest = host.screen.clone();
    for to in [second, one] {
        host.down(to.0, to.1);
        host.run(10);
        assert!(host.changed_since(&rest).is_some(), "it is lifted");
        host.up(to.0, to.1);
        host.settle();
    }
    assert_eq!(selected.get(), 0);
    assert!(host.screen == rest, "a trace is left");
}
