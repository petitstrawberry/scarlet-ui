use super::*;
use crate::accessibility::AccessibilityRole;
use crate::event::{Event, MouseButton, MouseEvent};
use crate::geometry::{Point, Size};
use crate::pipeline::RenderingPipeline;
use crate::state::{Listenable, State, generate_state_id};
use crate::view::ViewExt;
use crate::views::{
    Button, GridView, LazyVStack, ScrollView, Select, Slider, Text, TextField, Toggle, VStack,
    Window,
};
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::RefCell;

struct Depth;

impl EnvironmentKey for Depth {
    type Value = u32;

    fn default_value() -> u32 {
        0
    }
}

struct Name;

impl EnvironmentKey for Name {
    type Value = String;

    fn default_value() -> String {
        "nobody".into()
    }
}

type Log = Rc<RefCell<Vec<(&'static str, u32, String)>>>;

/// Writes down what it reads, and does so again when `tick` changes.
#[derive(Clone)]
struct Reader {
    label: &'static str,
    log: Log,
    tick: State<u32>,
}

impl View for Reader {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            view.log
                .borrow_mut()
                .push((view.label, Depth::current(), Name::current()));
            Box::new(Text::new(view.label).frame(100.0, 20.0))
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.tick]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Describes its content from a function whenever `tick` changes.
#[derive(Clone)]
struct Host<F>(F, State<u32>);

impl<V: View + Clone, F: Fn(u32) -> V + Clone + 'static> View for Host<F> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            Box::new((view.0)(view.1.get()))
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.1]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn state<T>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

struct Readers {
    log: Log,
    tick: State<u32>,
}

impl Readers {
    fn new() -> Self {
        Self {
            log: Log::default(),
            tick: state(0),
        }
    }

    fn reader(&self, label: &'static str) -> Reader {
        Reader {
            label,
            log: self.log.clone(),
            tick: self.tick.clone(),
        }
    }

    #[track_caller]
    fn expect(&self, expected: &[(&'static str, u32, &str)]) {
        let mut seen = self.log.take();
        seen.sort();
        seen.dedup();
        let expected: Vec<_> = expected
            .iter()
            .map(|(label, depth, name)| (*label, *depth, name.to_string()))
            .collect();
        assert_eq!(seen, expected);
    }
}

fn mounted(content: impl View + Clone) -> RenderingPipeline {
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_root(
        Window::new("Test", content)
            .decorated(false)
            .size(Size::new(300.0, 300.0))
            .create_element(),
    );
    pipeline.layout_initial();
    pipeline
}

fn window(content: impl View + Clone) -> RenderingPipeline {
    let mut pipeline = mounted(content);
    pipeline.render_for_present().unwrap();
    pipeline
}

fn click(pipeline: &mut RenderingPipeline, x: i32, y: i32) {
    pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x, y }));
    pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
        button: MouseButton::Left,
        x,
        y,
        click_count: 1,
    }));
    pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonReleased {
        button: MouseButton::Left,
        x,
        y,
        click_count: 1,
    }));
    pipeline.render_for_present().unwrap();
}

#[test]
fn the_closest_value_counts_and_siblings_do_not_see_it() {
    let readers = Readers::new();
    let mut pipeline = window(VStack::new((
        readers.reader("a"),
        VStack::new((
            readers.reader("b"),
            readers.reader("c").environment::<Depth>(2),
        ))
        .environment::<Depth>(1)
        .environment::<Name>("someone".into()),
        readers.reader("d"),
    )));
    let expected = [
        ("a", 0, "nobody"),
        ("b", 1, "someone"),
        ("c", 2, "someone"),
        ("d", 0, "nobody"),
    ];
    readers.expect(&expected);

    // Rebuilding on their own, they see the same.
    readers.tick.set(1);
    pipeline.render_for_present().unwrap();
    readers.expect(&expected);
    assert_eq!(Depth::current(), 0, "nothing is left behind");
}

#[test]
fn a_new_value_reaches_everything_inside() {
    let readers = Readers::new();
    let depth = state(1);
    let reader = readers.reader("a");
    let mut pipeline = window(Host(
        move |depth| VStack::new((reader.clone(),)).environment::<Depth>(depth),
        depth.clone(),
    ));
    readers.expect(&[("a", 1, "nobody")]);
    depth.set(5);
    pipeline.render_for_present().unwrap();
    readers.expect(&[("a", 5, "nobody")]);
    readers.tick.set(1);
    pipeline.render_for_present().unwrap();
    readers.expect(&[("a", 5, "nobody")]);
}

#[test]
fn rows_built_while_scrolling_see_it() {
    let readers = Readers::new();
    let row = readers.reader("row");
    let cell = readers.reader("cell");
    let mut pipeline = window(VStack::new((
        ScrollView::new(LazyVStack::new(500, 20.0, move |_| row.clone()))
            .frame(300.0, 100.0)
            .environment::<Depth>(3),
        GridView::new(
            state((0..500).collect::<Vec<u32>>()),
            state(None),
            2,
            20.0,
            move |_, _, _| cell.clone(),
        )
        .frame(300.0, 100.0)
        .environment::<Depth>(4),
    )));
    let expected = [("cell", 4, "nobody"), ("row", 3, "nobody")];
    readers.expect(&expected);
    for y in [50, 160] {
        pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x: 50, y }));
        for _ in 0..10 {
            pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
                delta_x: 0,
                delta_y: -200,
                x: 50,
                y,
                source: crate::event::ScrollSource::Wheel,
                phase: crate::event::WheelPhase::Moved,
            }));
            pipeline.render_for_present().unwrap();
        }
    }
    readers.expect(&expected);
}

#[test]
fn a_sheet_sees_what_surrounds_its_presenter() {
    let readers = Readers::new();
    let shown = state(false);
    let depth = state(1);
    let (reader, sheet) = (readers.reader("sheet"), shown.clone());
    let mut pipeline = window(Host(
        move |depth| {
            let reader = reader.clone();
            Text::new("Presenter")
                .sheet(sheet.clone(), move || reader.clone())
                .disabled(true)
                .environment::<Depth>(depth)
        },
        depth.clone(),
    ));
    readers.expect(&[]);
    shown.set(true);
    pipeline.render_for_present().unwrap();
    readers.expect(&[("sheet", 1, "nobody")]);
    depth.set(2);
    pipeline.render_for_present().unwrap();
    readers.expect(&[("sheet", 2, "nobody")]);
}

#[test]
fn a_sheet_keeps_its_content_when_its_presenter_is_disabled() {
    fn field(element: &dyn Element) -> Option<crate::element::ElementId> {
        let object = element.render_object();
        if object.is_some_and(|object| object.as_any().is::<crate::views::TextFieldRenderObject>())
        {
            return Some(element.id());
        }
        element
            .children()
            .iter()
            .find_map(|child| field(child.as_ref()))
    }

    let (off, shown, text) = (state(0), state(true), state(String::new()));
    let mut pipeline = window(Host(
        move |off| {
            let text = text.clone();
            Text::new("Presenter")
                .sheet(shown.clone(), move || TextField::new(text.clone()))
                .disabled(off == 1)
        },
        off.clone(),
    ));
    let before = field(pipeline.element_tree().root().unwrap());
    assert!(before.is_some());
    off.set(1);
    pipeline.render_for_present().unwrap();
    assert_eq!(field(pipeline.element_tree().root().unwrap()), before);
}

#[test]
fn a_view_that_panics_leaves_no_environment_behind() {
    let result = std::panic::catch_unwind(|| {
        let _scope = Values::NONE.with::<Depth>(7).enter();
        assert_eq!(Depth::current(), 7);
        panic!("expected by this test");
    });
    assert!(result.is_err());
    assert_eq!(Depth::current(), 0);
}

#[test]
fn a_disabled_view_disables_its_controls_until_it_is_enabled() {
    let off = state(1);
    let (on, volume, text, choice) = (state(false), state(0.5), state(String::new()), state(0));
    let clicks = Rc::new(core::cell::Cell::new((0, 0)));
    let mut pipeline = {
        let (on, clicks) = (on.clone(), clicks.clone());
        window(Host(
            move |off| {
                let (button, tap) = (clicks.clone(), clicks.clone());
                VStack::new((
                    Toggle::new(on.clone()).frame(60.0, 30.0),
                    Button::new("Button")
                        .on_click(move || button.set((button.get().0 + 1, button.get().1)))
                        .frame(100.0, 30.0),
                    Text::new("Tap")
                        .frame(100.0, 30.0)
                        .on_click(move || tap.set((tap.get().0, tap.get().1 + 1))),
                    Slider::new(volume.clone()).frame(100.0, 30.0),
                    TextField::new(text.clone())
                        .autofocus(true)
                        .frame(100.0, 30.0),
                    Select::new(alloc::vec!["A".into()], choice.clone()).frame(100.0, 30.0),
                ))
                .disabled(false)
                .disabled(off == 1)
            },
            off.clone(),
        ))
    };
    let controls = |pipeline: &mut RenderingPipeline| {
        let tree = pipeline.accessibility_tree();
        let found: Vec<_> = tree
            .nodes
            .iter()
            .filter(|node| {
                [
                    AccessibilityRole::Switch,
                    AccessibilityRole::Button,
                    AccessibilityRole::Slider,
                    AccessibilityRole::TextField,
                    AccessibilityRole::ComboBox,
                ]
                .contains(&node.properties.role)
            })
            .map(|node| (node.bounds.center(), node.properties.disabled))
            .collect();
        assert_eq!(found.len(), 6);
        found
    };
    let press_all = |pipeline: &mut RenderingPipeline, at: &[(Point, bool)]| {
        for (center, _) in &at[..3] {
            click(pipeline, center.x as i32, center.y as i32);
        }
    };

    let at = controls(&mut pipeline);
    assert!(at.iter().all(|(_, disabled)| *disabled));
    press_all(&mut pipeline, &at);
    assert_eq!((on.get(), clicks.get()), (false, (0, 0)));
    // A control that rebuilds on its own stays disabled.
    on.set(true);
    pipeline.render_for_present().unwrap();
    assert!(controls(&mut pipeline)[0].1);
    on.set(false);

    off.set(0);
    pipeline.render_for_present().unwrap();
    assert!(
        controls(&mut pipeline)
            .iter()
            .all(|(_, disabled)| !*disabled)
    );
    press_all(&mut pipeline, &at);
    assert_eq!((on.get(), clicks.get()), (true, (1, 1)));

    off.set(1);
    pipeline.render_for_present().unwrap();
    assert!(
        controls(&mut pipeline)
            .iter()
            .all(|(_, disabled)| *disabled)
    );
    press_all(&mut pipeline, &at);
    assert_eq!((on.get(), clicks.get()), (true, (1, 1)));
}

/// The color furthest from gray in the first frame of a window.
fn strongest_color(content: impl View + Clone) -> u8 {
    let mut pipeline = mounted(content);
    let crate::renderer::PresentedFrame::Cpu { buffer, .. } =
        pipeline.render_for_present().unwrap()
    else {
        panic!("not painted by the CPU");
    };
    (0..300 * 300)
        .map(|at| {
            let pixel = buffer.get_pixel(at % 300, at / 300).unwrap();
            let [a, b, c, _] = pixel.to_le_bytes();
            a.max(b).max(c) - a.min(b).min(c)
        })
        .max()
        .unwrap()
}

#[test]
fn disabled_toggles_and_sliders_look_disabled() {
    let toggle = |off| strongest_color(Toggle::new(state(true)).disabled(off));
    let slider = |off| strongest_color(Slider::new(state(0.9)).disabled(off));
    assert!(toggle(true) < toggle(false) / 2);
    assert!(slider(true) < slider(false) / 2);
}
