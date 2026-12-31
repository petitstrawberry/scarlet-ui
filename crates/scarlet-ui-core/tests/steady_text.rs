//! What stands beside a control stays in place while its text changes. All this
//! runs with two fonts whose digits differ in width, with and without digits for
//! tables.

use scarlet_ui_core::accessibility::AccessibilityNode;
use scarlet_ui_core::accessibility::AccessibilityRole::{self, Button as ButtonNode, Dialog};
use scarlet_ui_core::element::ComponentElement;
use scarlet_ui_core::graphics::set_default_font;
use scarlet_ui_core::pipeline::RenderingPipeline;
use scarlet_ui_core::prelude::*;
use scarlet_ui_core::state::{Listenable, generate_state_id};
use scarlet_ui_core::{Element, LayoutConstraints};
use std::any::Any;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::Duration;

/// The default font is the same for all tests.
static FONT: Mutex<()> = Mutex::new(());

fn with_fonts(test: impl Fn()) {
    let _guard = FONT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let fonts: [&[u8]; 2] = [
        include_bytes!("../src/testing/fonts/digits.ttf"),
        include_bytes!("../src/testing/fonts/digits-tabular.ttf"),
    ];
    for font in fonts {
        set_default_font(font).unwrap();
        test();
    }
}

fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

struct Host(RenderingPipeline);

impl Host {
    fn new(content: impl View + Clone) -> Self {
        let mut pipeline = RenderingPipeline::new();
        let window = Window::new("Test", content.padding(20.0)).decorated(false);
        pipeline.set_root(window.size(Size::new(600.0, 300.0)).create_element());
        pipeline.layout_initial();
        let mut host = Self(pipeline);
        host.frame();
        host
    }

    fn frame(&mut self) {
        self.0.render_for_present().unwrap();
        self.0.advance_visual_animations(Duration::from_secs(1));
        self.0.render_for_present().unwrap();
    }

    fn find(&self, role: AccessibilityRole, label: &str) -> AccessibilityNode {
        let tree = self.0.accessibility_tree();
        let found = (tree.nodes.iter())
            .find(|node| node.properties.role == role && node.properties.label == label);
        found
            .unwrap_or_else(|| panic!("no {label:?} in {tree:#?}"))
            .clone()
    }
}

/// A view that is described anew when a state changes.
#[derive(Clone)]
struct Rebuilt<T: Clone + 'static> {
    state: State<T>,
    build: Rc<dyn Fn(T) -> Box<dyn View>>,
}

impl<T: Clone + 'static> Rebuilt<T> {
    fn new<V: View>(state: State<T>, build: impl Fn(T) -> V + 'static) -> Self {
        let build = Rc::new(move |value| Box::new(build(value)) as Box<dyn View>);
        Self { state, build }
    }
}

impl<T: Clone + 'static> View for Rebuilt<T> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            (view.build)(view.state.get())
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.state]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn time(hour: u8, minute: u8, second: u8) -> Time {
    Time::new(hour, minute, second).unwrap()
}

/// The left edge of the view after a control, for each value.
fn edges<T: Clone + 'static, V: View + Clone>(
    values: impl IntoIterator<Item = T>,
    start: T,
    control: impl Fn(State<T>) -> V,
) -> Vec<f32> {
    let value = state(start);
    let row = HStack::new((control(value.clone()), Button::new("Next"))).spacing(8.0);
    let mut host = Host::new(row);
    (values.into_iter())
        .map(|new| {
            value.set(new);
            host.frame();
            host.find(ButtonNode, "Next").bounds.left()
        })
        .collect()
}

fn assert_same(edges: &[f32]) {
    assert!(edges.windows(2).all(|two| two[0] == two[1]), "{edges:?}");
}

fn times() -> Vec<Time> {
    let hours = (0..24).map(|hour| time(hour, 0, 0));
    let minutes = (0..60).step_by(7).map(|minute| time(11, minute, minute));
    hours.chain(minutes).chain([time(12, 58, 58)]).collect()
}

#[test]
fn a_time_field_keeps_its_width() {
    with_fonts(|| {
        let formats: [fn() -> TimeFormat; 4] = [
            TimeFormat::english,
            TimeFormat::japanese,
            || TimeFormat::english().twelve_hour(true),
            || TimeFormat::japanese().twelve_hour(true),
        ];
        for format in formats {
            for seconds in [false, true] {
                assert_same(&edges(times(), time(1, 11, 11), |at| {
                    TimePicker::new(at).format(format()).seconds(seconds)
                }));
            }
        }
        // Words of the application.
        let words = |time: Time, _: bool| match (time.hour(), time.minute()) {
            (12, 0) => "Noon, when all are at lunch".to_string(),
            (hour, 0) => format!("{hour} o'clock"),
            (hour, minute) => format!("{minute} past {hour}"),
        };
        assert_same(&edges(times(), time(1, 11, 0), move |at| {
            TimePicker::new(at).format(TimeFormat::english().text(words))
        }));
        // The hour with a word of its own is not the widest one at other times.
        let words = |time: Time, _: bool| match (time.hour(), time.minute()) {
            (12, 0) => "AAAAAAAAAAAAAA".to_string(),
            (11, minute) => format!("{minute} AAAAAAAAAAAA"),
            (hour, minute) => format!("{minute} {hour}"),
        };
        assert_same(&edges(times(), time(1, 11, 0), move |at| {
            TimePicker::new(at).format(TimeFormat::english().text(words))
        }));
    });
}

#[test]
fn a_date_field_keeps_its_width() {
    with_fonts(|| {
        let days = || {
            (0..366)
                .step_by(9)
                .map(|day| Date::new(2028, 1, 1).unwrap().add_days(day))
        };
        let start = Date::new(2027, 5, 1).unwrap();
        for format in [CalendarFormat::english, CalendarFormat::japanese] {
            assert_same(&edges(days(), start, |date| {
                DatePicker::new(date).format(format())
            }));
        }
        let names = ["Mon", "Tuesday", "Wed", "Thu", "Fri", "Sat", "Sun"];
        let long =
            move |date: Date| format!("{} {}", names[date.weekday() as usize % 7], date.day());
        assert_same(&edges(days(), start, move |date| {
            DatePicker::new(date).format(CalendarFormat::english().date(long))
        }));
        // The longest month does not have the longest weekday on its last days.
        let both = |date: Date| {
            let weekday = if date.weekday() == 3 {
                "AAAAAAAAAA"
            } else {
                "A"
            };
            let month = if date.month() == 6 { "P" } else { "PPPP" };
            format!("{weekday} {month} {}", date.day())
        };
        let all = (0..366).map(|day| Date::new(2028, 1, 1).unwrap().add_days(day));
        assert_same(&edges(all, start, move |date| {
            DatePicker::new(date).format(CalendarFormat::english().date(both))
        }));
    });
}

#[test]
fn a_field_follows_a_new_format() {
    with_fonts(|| {
        let long = state(false);
        let at = state(time(9, 0, 0));
        let row = Rebuilt::new(long.clone(), move |long| {
            let format = TimeFormat::english().twelve_hour(long);
            HStack::new((
                TimePicker::new(at.clone()).format(format),
                Button::new("Next"),
            ))
        });
        let mut host = Host::new(row);
        let edge = |host: &Host| host.find(ButtonNode, "Next").bounds.left();
        let first = edge(&host);
        long.set(true);
        host.frame();
        assert!(edge(&host) > first);
        long.set(false);
        host.frame();
        assert_eq!(edge(&host), first);
    });
}

#[test]
fn a_frame_wins_over_the_reserved_width() {
    with_fonts(|| {
        let picker = |at| TimePicker::new(at).frame(60.0, 28.0);
        let framed = edges([time(12, 0, 0)], time(9, 0, 0), picker);
        let free = edges([time(12, 0, 0)], time(9, 0, 0), TimePicker::new);
        assert!(framed[0] < free[0]);
    });
}

#[test]
fn a_stepper_keeps_its_buttons_in_place() {
    with_fonts(|| {
        let words = |value: i32| match value {
            3 => "Three of them".to_string(),
            value => value.to_string(),
        };
        assert_same(&edges(0..=12, 0, move |value| {
            Stepper::new(value).range(0..=12).label(words)
        }));
        // Without a range it only grows.
        let seen = edges([5, 1000, 7, 1111], 5, move |value| {
            Stepper::new(value).label(words)
        });
        assert!(seen[1] > seen[0]);
        assert_same(&seen[1..]);
    });
}

#[test]
fn text_can_have_room_for_others() {
    with_fonts(|| {
        let toggled = state(false);
        let reserving = |on: bool| {
            Text::new(if on { "On" } else { "Off, for now" })
                .reserve_width_for(["On", "Off, for now"])
        };
        let row = Rebuilt::new(toggled.clone(), move |on| {
            HStack::new((reserving(on), Button::new("Next")))
        });
        let mut host = Host::new(row);
        let edge = |host: &Host| host.find(ButtonNode, "Next").bounds.left();
        let off = edge(&host);
        toggled.set(true);
        host.frame();
        assert_eq!(edge(&host), off);

        let width = |text: Text, most: f32| {
            let mut element = text.create_element();
            element.layout(LayoutConstraints::loose(most, 100.0)).width
        };
        let own = width(Text::new("Off, for now"), 500.0);
        assert_eq!(
            width(Text::new("On").reserve_width_for(["Off, for now"]), 500.0),
            own
        );
        // A wider text than those gets its own width, and a parent has the last word.
        assert_eq!(
            width(Text::new("Off, for now").reserve_width_for(["On"]), 500.0),
            own
        );
        assert_eq!(
            width(Text::new("On").reserve_width_for(["Off, for now"]), 30.0),
            30.0
        );
        let none: [&str; 0] = [];
        assert_eq!(
            width(Text::new("On").reserve_width_for(none), 500.0),
            width(Text::new("On"), 500.0)
        );
    });
}

#[test]
fn a_number_in_a_text_keeps_its_width() {
    with_fonts(|| {
        let width = |percent: i32| {
            let text = Text::new(format!("{percent}%")).monospaced_digits();
            let mut element = text.reserve_width_for(["100%"]).create_element();
            element.layout(LayoutConstraints::loose(500.0, 100.0)).width
        };
        assert!((0..=100).all(|percent| width(percent) == width(100)));
    });
}

/// A field that opens a panel in which the width of the field changes.
#[test]
fn an_open_panel_stays_while_its_view_gets_another_width() {
    with_fonts(|| {
        let (shown, width) = (state(true), state(100.0f32));
        let above = state(10.0f32);
        let both = [width.clone(), above.clone()];
        let content = move |height: f32, wide: f32, shown: &State<bool>| {
            VStack::new((
                Text::new("Above").frame(20.0, height),
                Button::new("Field")
                    .frame(wide, 28.0)
                    .popover(shown.clone(), || Text::new("Panel").padding(20.0))
                    .presentation_label("Options"),
                Spacer::new(),
            ))
            .alignment(Alignment::Leading)
        };
        let [wide, high] = both;
        let row = Rebuilt::new(wide.clone(), move |wide| {
            let shown = shown.clone();
            Rebuilt::new(high.clone(), move |high| content(high, wide, &shown))
        });
        let mut host = Host::new(row);
        let panel = |host: &Host| {
            let bounds = host.find(Dialog, "Options").bounds;
            (bounds.left(), bounds.top())
        };
        let first = panel(&host);
        for new in [140.0, 60.0, 100.0] {
            width.set(new);
            host.frame();
            assert_eq!(panel(&host), first, "field {new} wide");
        }
        above.set(30.0);
        host.frame();
        assert_eq!(panel(&host), (first.0, first.1 + 20.0), "it still follows");

        // In another window, the view is where it would have been from the start.
        width.set(140.0);
        host.frame();
        let held = panel(&host);
        host.0.resize(Size::new(500.0, 300.0));
        host.frame();
        assert!(panel(&host).0 > held.0, "centered on the wider view");
    });
}

/// A view that is scaled together with what is around it does not get another
/// size of its own.
#[test]
fn an_open_panel_follows_a_view_that_is_scaled() {
    with_fonts(|| {
        let place = |scales: [f32; 2]| {
            let scale = state(scales[0]);
            let shown = state(true);
            let view = Rebuilt::new(scale.clone(), move |scale| {
                let field = Button::new("Field")
                    .frame(100.0, 28.0)
                    .popover(shown.clone(), || Text::new("Panel").padding(20.0))
                    .presentation_label("Options");
                HStack::new((Text::new("Beside").frame(260.0, 28.0), field)).scale_effect(scale)
            });
            let mut host = Host::new(view);
            scale.set(scales[1]);
            host.frame();
            host.find(Dialog, "Options").bounds
        };
        let expected = place([1.0, 1.0]);
        for start in [0.0, 0.8] {
            let found = place([start, 1.0]);
            let far = (found.left() - expected.left()).abs();
            assert!(far <= 1.0, "{start}: {found:?} {expected:?}");
        }
    });
}

/// The place of each part of a text, as a view beside it shows.
fn width_of(view: impl View) -> f32 {
    let mut element = view.create_element();
    element.layout(LayoutConstraints::loose(500.0, 100.0)).width
}

#[test]
fn digits_get_equal_room_and_other_text_keeps_its_own() {
    with_fonts(|| {
        let even = |text: &str| width_of(Text::new(text).font_size(40.0).monospaced_digits());
        let own = |text: &str| width_of(Text::new(text).font_size(40.0));
        for shape in ["0", "00:00", "P0 A0.0", "0000000000"] {
            for digit in '1'..='9' {
                let text = shape.replace('0', &digit.to_string());
                assert_eq!(even(&text), even(shape), "{text}");
            }
        }
        // Not mixed with what was kept of the same text, in any order.
        let narrow = own("11:11");
        assert!(even("11:11") > narrow);
        assert_eq!(own("11:11"), narrow);
        // The font has another colon for tables.
        assert_eq!(even("AMP: MAP"), own("AMP: MAP"));

        let span = |text: &str| {
            let span = TextSpan::new(text).font_size(40.0).monospaced_digits();
            width_of(RichText::new(span))
        };
        assert_eq!(span("11:11"), span("08:58"));
        assert!(width_of(RichText::new("11:11").font_size(40.0)) < span("11:11"));
    });
}
