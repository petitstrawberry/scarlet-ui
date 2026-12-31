//! What the moving marks of bars and of a picker draw, command for command, so
//! that a change of what they have in common is seen.
//!
//! Labels have signs without a width, so that no font has a say in where
//! anything is. Set `WRITE_GOLDEN` to write the lists anew after a wanted
//! change, and `WRITE_FRAMES` to a file name to see each frame as well.

use super::*;
use crate::accessibility::AccessibilityRole;
use crate::element::Element;
use crate::event::{Event, MouseButton, MouseEvent, TouchChange, TouchFrame, TouchPhase};
use crate::pipeline::RenderingPipeline;
use crate::renderer::PaintCommand;
use crate::state::{State, generate_state_id};
use crate::view::{View, ViewExt};
use crate::views::navigation::{
    NavigationLink, NavigationPresentation, NavigationSidebarStyle, NavigationView,
};
use crate::views::{
    ChromeStyle, Picker, PickerStyle, Rectangle, TabBarPlacement, TabItem, TabStyle, TabView,
    Window,
};
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

fn name(count: usize) -> String {
    "\u{200b}".repeat(count + 1)
}

fn place(rect: Rect) -> String {
    let (at, size) = (rect.origin, rect.size);
    alloc::format!("{},{} {}x{}", at.x, at.y, size.width, size.height)
}

fn ink(color: Color) -> String {
    alloc::format!("{}/{}/{}/{}", color.r, color.g, color.b, color.a)
}

fn write_down(out: &mut String, commands: &[PaintCommand]) {
    for command in commands {
        let line = match command {
            PaintCommand::FillRoundedRect {
                rect,
                corner_radius,
                color,
            } => alloc::format!("fill {} r{corner_radius} {}", place(*rect), ink(*color)),
            PaintCommand::StrokeRoundedRect {
                rect,
                corner_radius,
                stroke_width,
                color,
            } => alloc::format!(
                "line {} r{corner_radius} w{stroke_width} {}",
                place(*rect),
                ink(*color)
            ),
            PaintCommand::DrawRoundedRectShadow {
                rect,
                corner_radius,
                offset,
                blur_radius,
                spread_radius,
                color,
            } => alloc::format!(
                "shadow {} r{corner_radius} by {},{} b{blur_radius} s{spread_radius} {}",
                place(*rect),
                offset.dx,
                offset.dy,
                ink(*color)
            ),
            PaintCommand::BackdropFilterRoundedRect {
                rect,
                corner_radius,
                blur_radius,
                tint,
                refraction,
            } => alloc::format!(
                "glass {} r{corner_radius} b{blur_radius} {} f{refraction}",
                place(*rect),
                ink(*tint)
            ),
            PaintCommand::PushClip {
                rect,
                corner_radius,
            } => alloc::format!("clip {} r{corner_radius}", place(*rect)),
            // How high a line of text is belongs to the font.
            PaintCommand::DrawText {
                position,
                text,
                color,
                font_size_px,
                ..
            } => alloc::format!(
                "text {} at {} {} {font_size_px}",
                text.chars().count(),
                position.x,
                ink(*color)
            ),
            PaintCommand::DrawTransformed { transform, list } => {
                writeln!(out, "  through {transform:?}").unwrap();
                write_down(out, list.context().commands());
                continue;
            }
            command => alloc::format!("{command:?}"),
        };
        writeln!(out, "  {line}").unwrap();
    }
}

struct Script {
    pipeline: RenderingPipeline,
    role: AccessibilityRole,
    items: AccessibilityRole,
    out: String,
    /// Each frame in full, for whoever looks for a difference.
    frames: String,
}

impl Script {
    fn new(content: impl View + Clone, role: AccessibilityRole, items: AccessibilityRole) -> Self {
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("Test", content)
                .decorated(false)
                .size(Size::new(400.0, 300.0))
                .create_element(),
        );
        pipeline.layout_initial();
        let _ = pipeline.render_for_present();
        Self {
            pipeline,
            role,
            items,
            out: String::new(),
            frames: String::new(),
        }
    }

    fn commands(&self) -> String {
        fn find(element: &dyn Element, role: AccessibilityRole) -> Option<&dyn Element> {
            if element.accessibility().is_some_and(|info| {
                info.properties.role == role
                    || (info.parts.iter()).any(|part| part.properties.role == role)
            }) {
                return Some(element);
            }
            (element.children().iter()).find_map(|child| find(child.as_ref(), role))
        }
        let root = self.pipeline.element_tree().root().unwrap();
        let element = find(root, self.role).expect("the bar is there");
        let _environment = element.environment().map(|values| values.enter());
        let object = element.render_object().unwrap();
        let mut ctx = PaintContext::new();
        object.paint(&mut ctx, Point::ZERO);
        object.paint_overlay(&mut ctx, Point::ZERO);
        let mut out = String::new();
        writeln!(out, "  glass: {}", object.reads_backdrop()).unwrap();
        let outsets = object.paint_outsets();
        writeln!(out, "  beyond: {outsets:?}").unwrap();
        write_down(&mut out, ctx.commands());
        out
    }

    /// Write down all that is drawn now.
    fn note(&mut self, what: &str) {
        let commands = self.commands();
        writeln!(self.out, "{what}").unwrap();
        self.out.push_str(&commands);
    }

    /// Write down a sum of what each frame draws, until nothing moves.
    fn play(&mut self, most: usize) {
        for frame in 1..=most {
            if !self.pipeline.has_visual_animation() {
                writeln!(self.out, "at rest after {} frames", frame - 1).unwrap();
                return;
            }
            // Nothing but the object itself has to be drawn for this.
            self.pipeline.advance_visual_animations(ms(16));
            let commands = self.commands();
            // FNV-1a
            let sum = commands.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |sum, b| {
                (sum ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3)
            });
            writeln!(self.out, "+{} {sum:016x}", commands.lines().count()).unwrap();
            writeln!(self.frames, "{sum:016x}\n{commands}").unwrap();
        }
    }

    fn mouse(&mut self, event: MouseEvent) {
        self.pipeline.handle_event(&Event::Mouse(event));
    }

    fn move_to(&mut self, (x, y): (f32, f32)) {
        self.mouse(MouseEvent::Moved { x, y });
    }

    fn down(&mut self, (x, y): (f32, f32)) {
        self.move_to((x, y));
        let (button, click_count) = (MouseButton::Left, 1);
        self.mouse(MouseEvent::ButtonPressed {
            button,
            x,
            y,
            click_count,
        });
    }

    fn up(&mut self, (x, y): (f32, f32)) {
        let (button, click_count) = (MouseButton::Left, 1);
        self.mouse(MouseEvent::ButtonReleased {
            button,
            x,
            y,
            click_count,
        });
    }

    fn touch(&mut self, serial: u64, phase: TouchPhase, (x, y): (f32, f32)) {
        let time_ns = serial * 16_000_000;
        self.pipeline.handle_event(&Event::TouchFrame(TouchFrame {
            seat_id: 1,
            serial: serial as _,
            time_ns,
            changes: alloc::vec![TouchChange {
                seat_id: 1,
                serial: serial as _,
                time_ns,
                id: 5,
                phase,
                x,
                y,
                pressure: None,
                touch_major: None,
            }],
        }));
    }

    fn item(&self, index: usize) -> (f32, f32) {
        let tree = self.pipeline.accessibility_tree();
        let mut items = (tree.nodes.iter()).filter(|node| node.properties.role == self.items);
        let center = items.nth(index).unwrap().bounds.center();
        (center.x, center.y)
    }

    fn run(&mut self, selected: &State<usize>) {
        const AWAY: (f32, f32) = (399.0, 150.0);
        let [first, second, third] = [0, 1, 2].map(|index| self.item(index));
        self.note("rest");
        self.move_to(second);
        self.note("hovered");
        self.move_to(first);
        self.note("hovered, the selected one");

        self.down(second);
        self.note("pressed");
        self.play(5);
        self.note("rises");
        self.play(80);
        self.note("held");
        for part in [0.2, 0.6, 1.0] {
            let along = |a: f32, b: f32| a + (b - a) * part;
            self.move_to((along(second.0, third.0), along(second.1, third.1)));
            self.play(3);
        }
        self.note("dragged");
        self.up(third);
        let _ = self.pipeline.render_for_present();
        self.play(4);
        self.note("let go");
        self.play(120);
        self.move_to(AWAY);
        let _ = self.pipeline.render_for_present();
        self.play(120);
        self.note("chosen");

        self.touch(1, TouchPhase::Down, first);
        self.play(4);
        self.note("below a finger");
        self.touch(2, TouchPhase::Cancel, first);
        self.play(120);
        self.note("cancelled");

        selected.set(1);
        let _ = self.pipeline.render_for_present();
        self.play(3);
        self.note("a step from outside");
        self.play(120);
        self.note("arrived");
    }
}

/// Compare with what was written down before.
fn check(file: &str, golden: &str, out: &str, frames: &str) {
    if let Some(all) = std::env::var_os("WRITE_FRAMES") {
        std::fs::write(all, frames).unwrap();
    }
    if std::env::var_os("WRITE_GOLDEN").is_some() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/");
        std::fs::write(alloc::format!("{folder}{file}"), out).unwrap();
        return;
    }
    let mut title = "";
    for (now, before) in out.lines().zip(golden.lines()) {
        if before.starts_with('#') {
            title = before;
        }
        assert_eq!(now, before, "{title}");
    }
    assert_eq!(out.lines().count(), golden.lines().count());
}

fn page() -> impl View + Clone {
    Rectangle::new().fill(Color::rgb(60, 160, 200))
}

/// Play the script with a view, in light and in dark.
fn play<V: View + Clone>(
    out: &mut (String, String),
    title: &str,
    view: impl Fn() -> (V, State<usize>),
) {
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let (view, selected) = view();
        let view = view.color_scheme(scheme);
        let mut script = Script::new(view, AccessibilityRole::TabList, AccessibilityRole::Tab);
        script.run(&selected);
        writeln!(out.0, "# {title}, {scheme:?}\n{}", script.out).unwrap();
        writeln!(out.1, "# {title}, {scheme:?}\n{}", script.frames).unwrap();
    }
}

#[test]
fn tab_bars_draw_what_they_always_did() {
    let tabs = |change: fn(TabView) -> TabView, with_badges: bool| {
        let tab = |index: usize| {
            let tab = TabItem::new(name(index), page);
            // A dot, as the width of a number is up to the font.
            if with_badges && index > 0 {
                tab.badge(true)
            } else {
                tab
            }
        };
        let selected = State::new(generate_state_id(), 0);
        let view = TabView::with_selected_index((0..3).map(tab).collect(), selected.clone())
            .tab_padding(40.0);
        (change(view), selected)
    };
    let mut out = (String::new(), String::new());
    play(&mut out, "glass", || tabs(|view| view, false));
    play(&mut out, "glass at the bottom, with badges", || {
        tabs(|view| view.tab_bar_placement(TabBarPlacement::Bottom), true)
    });
    play(&mut out, "simple", || {
        tabs(|view| view.chrome_style(ChromeStyle::Simple), false)
    });
    play(&mut out, "a style of its own", || {
        let style = TabStyle::default()
            .background(Color::rgb(240, 230, 220))
            .selected(Color::rgb(200, 120, 40))
            .border(Color::rgb(90, 60, 30))
            .indicator(Color::RED, 3.0);
        let (view, selected) = tabs(|view| view, false);
        (view.style(style), selected)
    });
    let golden = include_str!("../../tests/golden/tab_bars.txt");
    check("tab_bars.txt", golden, &out.0, &out.1);
}

#[test]
fn the_bars_of_a_navigation_draw_what_they_always_did() {
    let navigation = |presentation, style| {
        let link = |index| NavigationLink::new(name(index), page).badge(index == 2);
        let view = NavigationView::new([0, 1, 2].map(link))
            .presentation(presentation)
            .sidebar_style(style)
            .sidebar_width(150.0);
        let selected = view.selected_index_state().clone();
        (view, selected)
    };
    let mut out = (String::new(), String::new());
    let floating = NavigationSidebarStyle::Floating;
    play(&mut out, "bottom bar", || {
        navigation(NavigationPresentation::BottomBar, floating)
    });
    play(&mut out, "sidebar", || {
        navigation(NavigationPresentation::Sidebar, floating)
    });
    let golden = include_str!("../../tests/golden/navigation_bars.txt");
    check("navigation_bars.txt", golden, &out.0, &out.1);
}

#[test]
fn a_segmented_picker_that_is_not_touched_draws_what_it_always_did() {
    let mut out = String::new();
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        for (count, chosen, enabled) in [
            (3, 0, true),
            (3, 1, true),
            (4, 3, true),
            (3, 9, true),
            (2, 1, false),
        ] {
            let state = State::new(generate_state_id(), chosen);
            let picker = Picker::new(state)
                .options((0..count).map(|index| (index, name(index))))
                .style(PickerStyle::Segmented)
                .enabled(enabled)
                .frame_width(260.0)
                .color_scheme(scheme);
            let mut script = Script::new(
                picker,
                AccessibilityRole::RadioGroup,
                AccessibilityRole::RadioButton,
            );
            let title = alloc::format!("# {chosen} of {count}, enabled: {enabled}, {scheme:?}");
            script.note("rest");
            let (first, second) = (script.item(0), script.item(1));
            script.move_to(second);
            script.note("hovered");
            script.move_to(first);
            script.note("hovered, the first one");
            script.move_to((399.0, 299.0));
            use crate::event::{KeyCode, KeyEvent, KeyModifiers};
            let (keycode, modifiers) = (KeyCode::Tab, KeyModifiers::empty());
            let tab = KeyEvent::Pressed { keycode, modifiers };
            script.pipeline.handle_event(&Event::Keyboard(tab));
            script.note("focused");
            writeln!(out, "{title}\n{}", script.out).unwrap();
        }
    }
    let golden = include_str!("../../tests/golden/segmented_picker.txt");
    check("segmented_picker.txt", golden, &out, "");
}
