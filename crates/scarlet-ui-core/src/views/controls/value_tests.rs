//! Controls for ranges, colors and times.

use super::tests::{Host, state};
use super::*;
use crate::backend::BackendFrame;
use crate::backend::PaintBackend;
use crate::accessibility::AccessibilityRole::{Button, Group, Meter, RadioButton, Slider};
use crate::accessibility::{AccessibilityNode, AccessibilityRole};
use crate::color::SystemColor;
use crate::event::TouchGesture;
use crate::view::ViewExt;
use crate::views::rebuilt::Rebuilt;
use crate::views::{HStack, Spacer, VStack};
use alloc::rc::Rc;
use alloc::string::ToString;
use core::cell::{Cell, RefCell};

const SPIN: AccessibilityRole = AccessibilityRole::Stepper;

/// At the top of the window, so that a popover has room.
fn at_top(view: impl View + Clone) -> impl View + Clone {
    VStack::new((view, Spacer::new()))
}

fn move_to(host: &mut Host, at: Point) {
    let (x, y) = (at.x as i32, at.y as i32);
    host.mouse(MouseEvent::Moved { x: x as f32, y: y as f32 });
}

fn beside(at: Point, x: f32, y: f32) -> Point {
    Point::new(at.x + x, at.y + y)
}

fn value(node: &AccessibilityNode) -> f32 {
    node.properties.range.unwrap().value
}

fn type_text(host: &mut Host, text: &str) {
    for c in text.chars() {
        (host.pipeline).handle_event(&Event::Keyboard(KeyEvent::Char { c }));
        host.frame();
    }
    host.tick(1000);
}

fn time(hour: u8, minute: u8) -> Time {
    Time::new(hour, minute, 0).unwrap()
}

#[test]
fn the_thumbs_of_a_range_move_and_do_not_pass_each_other() {
    let (lower, upper) = (state(20.0), state(80.0));
    let calls = Rc::new(RefCell::new(Vec::new()));
    let log = calls.clone();
    let mut host = Host::new(
        RangeSlider::new(lower.clone(), upper.clone())
            .range(0.0..=100.0)
            .step(5.0)
            .minimum_distance(10.0)
            .labels("From", "To")
            .on_change(move |from, to| log.borrow_mut().push((from, to))),
    );
    let from = host.find(Slider, "From").bounds.center();
    let to = host.find(Slider, "To").bounds.center();
    // The nearer one comes to the pointer.
    host.press_at(beside(from, 40.0, 0.0));
    let first = lower.get();
    assert!(first > 25.0 && first < 50.0, "{first}");
    assert_eq!(first % 5.0, 0.0);
    // It follows outside of the control too, but not past the other one.
    move_to(&mut host, beside(to, 60.0, 150.0));
    assert_eq!((lower.get(), upper.get()), (70.0, 80.0));
    host.release_at(beside(from, 0.0, 150.0));
    assert_eq!((lower.get(), upper.get()), (20.0, 80.0));
    move_to(&mut host, to);
    assert_eq!(upper.get(), 80.0, "let go");
    assert_eq!(calls.borrow().first(), Some(&(first, 80.0)));

    // The keys move the one that was used. Tab goes on to the other.
    host.key(KeyCode::Right);
    assert_eq!((lower.get(), upper.get()), (25.0, 80.0));
    host.key(KeyCode::Tab);
    host.key(KeyCode::Home);
    assert_eq!((lower.get(), upper.get()), (25.0, 35.0));
    host.key(KeyCode::End);
    assert_eq!(upper.get(), 100.0);

    let node = host.find(Slider, "To");
    assert_eq!(value(&node), 100.0);
    assert!(host.act(&node, AccessibilityAction::SetValue(52.0)));
    assert_eq!((lower.get(), upper.get()), (25.0, 50.0));
    assert!(host.act(&host.find(Slider, "From"), AccessibilityAction::Decrement));
    assert_eq!(lower.get(), 20.0);
}

#[test]
fn thumbs_that_meet_can_be_pulled_apart() {
    for (at, way) in [(1.0, -80.0_f32), (0.0, 80.0), (0.5, 80.0), (0.5, -80.0)] {
        let (lower, upper) = (state(at), state(at));
        let mut host = Host::new(RangeSlider::new(lower.clone(), upper.clone()));
        let thumb = host.find(Slider, "Minimum").bounds.center();
        host.press_at(beside(thumb, way.signum(), 0.0));
        move_to(&mut host, beside(thumb, way, 0.0));
        host.release_at(beside(thumb, way, 0.0));
        assert!(upper.get() - lower.get() > 0.1, "from {at} by {way}");
    }
}

#[test]
fn a_finger_drags_what_a_pointer_does() {
    let (lower, upper) = (state(0.2), state(0.8));
    let mut element = RangeSlider::new(lower.clone(), upper.clone()).create_element();
    element.layout(LayoutConstraints::loose(300.0, 100.0));
    let mut touch = |id: u64, phase: GesturePhase, x: i32| {
        element.handle_event(
            &Event::TouchGesture(TouchGesture::Drag {
                id,
                phase,
                x: x as f32,
                y: 10.0,
                delta_x: 0.0,
                delta_y: 0.0,
            }),
            Phase::Target,
        )
    };
    assert!(touch(1, GesturePhase::Started, 240));
    assert!(touch(1, GesturePhase::Moved, 180));
    let moved = upper.get();
    assert!(moved > 0.5 && moved < 0.7, "{moved}");
    assert!(touch(2, GesturePhase::Started, 90), "one for each thumb");
    let other = lower.get();
    assert!(other > 0.2 && other < 0.4, "{other}");
    assert!(!touch(3, GesturePhase::Started, 60), "and no more");
    assert!(touch(1, GesturePhase::Ended, 180));
    assert!(!touch(1, GesturePhase::Moved, 60));
    assert!(touch(2, GesturePhase::Cancelled, 60));
    assert_eq!((lower.get(), upper.get()), (other, moved));
}

#[test]
fn nothing_can_be_dragged_while_disabled() {
    let (lower, upper) = (state(0.2), state(0.8));
    let slider = RangeSlider::new(lower.clone(), upper.clone()).enabled(false);
    let mut host = Host::new(slider);
    let node = host.find(Slider, "Minimum");
    assert!(node.properties.disabled);
    let at = node.bounds.center();
    host.press_at(at);
    move_to(&mut host, beside(at, 50.0, 0.0));
    host.release_at(beside(at, 50.0, 0.0));
    assert!(!host.act(&node, AccessibilityAction::Increment));
    assert_eq!((lower.get(), upper.get()), (0.2, 0.8));
}

fn open_colors(picker: ColorPicker) -> Host {
    let mut host = Host::new(at_top(picker.label("Ink")));
    host.click(Button, "Ink");
    host
}

#[test]
fn a_color_is_chosen_in_the_area_and_on_the_bars() {
    let color = state(Color::rgb(200_u8, 40_u8, 40_u8));
    let calls = Rc::new(Cell::new(0));
    let count = calls.clone();
    let mut host = open_colors(
        ColorPicker::new(color.clone())
            .opacity(true)
            .on_change(move |_| count.set(count.get() + 1)),
    );
    let area = host.find(Slider, "Saturation").bounds;
    // Up to white, and out at the corner.
    host.press_at(area.center());
    let middle = color.get();
    assert!((middle.r - 0.5).abs() < 0.01 && (middle.g - 0.25).abs() < 0.01);
    move_to(&mut host, Point::new(1.0, 1.0));
    assert_eq!(color.get(), Color::WHITE);
    assert!(calls.get() >= 2);
    // White has no hue, but the way back leads to red.
    move_to(&mut host, Point::new(area.right() + 9.0, area.top() + 1.0));
    let red = color.get();
    assert!(red.r > 0.98 && red.g < 0.02 && red.b < 0.02, "{red:?}");
    host.release_at(Point::new(area.right() + 9.0, area.top() + 1.0));

    let hue = host.find(Slider, "Hue");
    assert_eq!(hue.properties.value, "0°");
    assert!(host.act(&hue, AccessibilityAction::SetValue(1.0 / 3.0)));
    let green = color.get();
    assert!(green.g > 0.98 && green.r < 0.02, "{green:?}");
    let opacity = host.find(Slider, "Opacity").bounds;
    host.click_at(opacity.center());
    assert!((color.get().a - 0.5).abs() < 0.02);
    host.key(KeyCode::End);
    assert_eq!(color.get().a, 1.0);
}

#[test]
fn an_opacity_that_cannot_be_chosen_stays() {
    let color = state(Color::rgba(200_u8, 40_u8, 40_u8, 128_u8));
    let alpha = color.get().a;
    let picker = ColorPicker::new(color.clone()).preset("Blue", Color::BLUE);
    let mut host = open_colors(picker);
    host.click(RadioButton, "Blue");
    assert_eq!(color.get(), Color::BLUE.with_opacity(alpha));
    assert!(is_checked(&host, "Blue"));
    let area = host.find(Slider, "Saturation").bounds.center();
    host.click_at(area);
    assert_eq!(color.get().a, alpha);
    assert!(!is_checked(&host, "Blue"));
}

fn is_checked(host: &Host, label: &str) -> bool {
    host.find(RadioButton, label).properties.toggled == Some(true)
}

#[test]
fn a_color_is_typed_and_chosen_with_the_keys() {
    let color = state(Color::BLACK);
    let presets = [("Red", Color::RED), ("Green", Color::GREEN)];
    let mut host = open_colors(ColorPicker::new(color.clone()).presets(presets));
    let field = host.find(AccessibilityRole::TextField, "Hex");
    let text =
        |node: AccessibilityNode| node.properties.text.unwrap().document.as_str().to_string();
    assert_eq!(text(field.clone()), "#000000");
    host.click_at(field.bounds.center());
    for _ in 0..7 {
        host.key(KeyCode::End);
        host.key(KeyCode::Backspace);
    }
    type_text(&mut host, "#1e90f");
    assert_eq!(color.get(), Color::BLACK, "not whole yet");
    type_text(&mut host, "f");
    assert_eq!(color.get(), Color::rgb(0x1E_u8, 0x90_u8, 0xFF_u8));
    // On to the presets.
    host.key(KeyCode::Tab);
    host.key(KeyCode::Right);
    assert_ne!(color.get(), Color::GREEN);
    host.key(KeyCode::Space);
    assert_eq!(color.get(), Color::GREEN);
    let field = host.find(AccessibilityRole::TextField, "Hex");
    assert_eq!(text(field), "#00FF00");
}

#[test]
fn a_picker_stays_open_while_its_color_describes_the_page_anew() {
    let color = state(Color::RED);
    let shown = color.clone();
    let view = Rebuilt::new(color.clone(), move |_| {
        at_top(ColorPicker::new(shown.clone()).label("Ink"))
    });
    let mut host = Host::new(view);
    host.click(Button, "Ink");
    let area = host.find(Slider, "Saturation").bounds;
    host.press_at(area.center());
    move_to(&mut host, Point::new(area.left(), area.center().y));
    let gray = color.get();
    assert!((gray.r - gray.b).abs() < 0.01, "{gray:?}");
    move_to(&mut host, Point::new(area.right() + 5.0, area.center().y));
    let red = color.get();
    assert!(red.r > 0.45 && red.g < 0.01 && red.b < 0.01, "{red:?}");
    host.release_at(area.center());
    host.key(KeyCode::Escape);
    host.tick(1000);
    let tree = host.pipeline.accessibility_tree();
    assert!(!tree.nodes.iter().any(|node| node.properties.role == Slider));
}

#[test]
fn only_the_picker_is_drawn_again_during_a_drag() {
    let color = state(Color::RED);
    let paints = Rc::new(Cell::new(0));
    let count = paints.clone();
    let other = Counted(count);
    let picker = ColorPicker::new(color.clone()).label("Ink");
    let mut host = Host::new(at_top(HStack::new((picker, Spacer::new(), other))));
    host.click(Button, "Ink");
    let area = host.find(Slider, "Saturation").bounds;
    // Painting on the screen repairs glass from below, unlike recording.
    host.pipeline.set_paint_backend(Box::new(Commands));
    let press = MouseEvent::ButtonPressed {
        button: MouseButton::Left,
        x: area.center().x,
        y: area.center().y,
        click_count: 1,
    };
    host.pipeline.handle_event(&Event::Mouse(press));
    let mut step = |x: f32| {
        // Without the check of the whole picture, which draws everything.
        let at = beside(area.center(), x, 0.0);
        host.pipeline.handle_event(&Event::Mouse(MouseEvent::Moved {
            x: at.x,
            y: at.y,
        }));
        host.pipeline.render_for_present().unwrap();
    };
    step(1.0);
    let before = (paints.get(), color.get());
    for x in 2..20 {
        step(x as f32);
    }
    assert_ne!(color.get(), before.1);
    assert_eq!(paints.get(), before.0);
}

/// Records what is drawn, as the backends on real windows do.
struct Commands;
impl PaintBackend for Commands {
    fn supports_retained_display_lists(&self) -> bool {
        true
    }
    fn resize(&mut self, _: Size, _: u32) {}
    fn render<'a>(
        &'a mut self,
        _: &PaintContext<'_>,
        _: Color,
        _: Option<&[Rect]>,
        _: Option<&[crate::platform::DamageRect]>,
    ) -> crate::error::Result<BackendFrame<'a>> {
        Ok(BackendFrame::External)
    }
}

/// A control that counts how often it is drawn.
#[derive(Clone)]
struct Counted(Rc<Cell<u32>>);

impl View for Counted {
    fn create_element(&self) -> Box<dyn Element> {
        self.control_element()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl ControlView for Counted {
    type Control = Self;

    fn control(&self) -> Self {
        self.clone()
    }
}

impl Control for Counted {
    fn measure(&mut self, _: LayoutConstraints) -> Size {
        Size::new(20.0, 20.0)
    }

    fn paint(&self, _: &mut PaintContext, _: Rect, _: &Interaction) {
        self.0.set(self.0.get() + 1);
    }

    fn activate(&mut self, _: Option<Point>) {}

    fn accessibility(&self) -> AccessibilityInfo {
        AccessibilityInfo::default()
    }

    fn replace(&mut self, _: Self) -> bool {
        false
    }
}

fn open_times(picker: TimePicker) -> Host {
    let mut host = Host::new(at_top(picker.label("Alarm")));
    host.click(Button, "Alarm");
    host
}

#[test]
fn a_time_is_chosen_with_the_keys() {
    let at = state(time(9, 30));
    let mut host = open_times(TimePicker::new(at.clone()).minute_step(15));
    host.key(KeyCode::Tab);
    host.key(KeyCode::Up);
    assert_eq!(at.get(), time(10, 30));
    // To the minutes, which go around without the hour.
    host.key(KeyCode::Tab);
    host.key(KeyCode::Up);
    host.key(KeyCode::Up);
    assert_eq!(at.get(), time(10, 0));
    host.key(KeyCode::Down);
    assert_eq!(at.get(), time(10, 45));
    host.key(KeyCode::Left);
    type_text(&mut host, "1");
    assert_eq!(at.get(), time(1, 45));
    type_text(&mut host, "730");
    assert_eq!(at.get(), time(17, 30));
    host.key(KeyCode::Escape);
    host.tick(1000);
    // Closed, the arrow keys take a step.
    host.key(KeyCode::Up);
    assert_eq!(at.get(), time(17, 45));
    host.key(KeyCode::Up);
    assert_eq!(at.get(), time(18, 0));
}

#[test]
fn a_time_is_clicked_dragged_and_turned() {
    let at = state(time(9, 30));
    let calls = Rc::new(RefCell::new(Vec::new()));
    let log = calls.clone();
    let picker = TimePicker::new(at.clone()).on_change(move |time| {
        log.borrow_mut().push(time.to_string());
    });
    let mut host = open_times(picker);
    let hours = host.find(SPIN, "Hour").bounds.center();
    let minutes = host.find(SPIN, "Minute").bounds.center();
    host.click_at(beside(hours, 0.0, 30.0));
    assert_eq!(at.get(), time(10, 30));
    host.click_at(beside(minutes, 0.0, -60.0));
    assert_eq!(at.get(), time(10, 28));
    // Held where it is, it changes nothing.
    host.click_at(hours);
    assert_eq!(at.get(), time(10, 28));
    // Down is back, and the column goes with the pointer.
    host.press_at(hours);
    move_to(&mut host, beside(hours, 0.0, 91.0));
    assert_eq!(at.get(), time(7, 28));
    move_to(&mut host, beside(hours, 0.0, 330.0));
    assert_eq!(at.get(), time(23, 28), "around midnight");
    host.release_at(beside(hours, 0.0, 330.0));
    assert_eq!(at.get(), time(23, 28));
    let mut turn_at = |place: Point, notches: f32| {
        let (x, y) = (place.x as i32, place.y as i32);
        host.mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: notches * -crate::event::WHEEL_LINE,
            x: x as f32,
            y: y as f32,
            source: ScrollSource::Wheel,
            phase: crate::event::WheelPhase::Moved,
        });
        host.tick(1000);
        at.get()
    };
    let mut turn = |notches: f32| turn_at(minutes, notches);
    assert_eq!(turn(1.0), time(23, 29));
    assert_eq!(calls.borrow().len(), 5);
    // Parts of a notch add up to one.
    for _ in 0..7 {
        assert_eq!(turn(0.125), time(23, 29));
    }
    assert_eq!(turn(0.125), time(23, 30));
    // But not for the way back, nor for another column.
    assert_eq!(turn(0.875), time(23, 30));
    assert_eq!(turn(-1.0), time(23, 29));
    assert_eq!(turn(0.875), time(23, 29));
    assert_eq!(turn_at(hours, 0.125), time(23, 29));
}

#[test]
fn a_column_goes_on_after_it_is_let_go_fast() {
    let at = state(time(9, 30));
    let mut host = open_times(TimePicker::new(at.clone()));
    let minutes = host.find(SPIN, "Minute").bounds.center();
    host.press_at(minutes);
    for step in 1..=10 {
        move_to(&mut host, beside(minutes, 0.0, step as f32 * -12.0));
        host.tick(16);
    }
    let held = at.get().minute();
    assert_eq!(held, 34);
    host.release_at(beside(minutes, 0.0, -120.0));
    let after = at.get().minute();
    assert!(after > held + 2 && after <= held + 12, "{after}");
    let still = host.screen.clone();
    host.tick(1000);
    assert!(host.screen == still, "at rest");
    assert!(!host.pipeline.has_visual_animation());
}

#[test]
fn times_keep_to_their_range_and_to_half_days() {
    let at = state(time(9, 30));
    let picker = TimePicker::new(at.clone())
        .range(time(9, 0)..=time(17, 30))
        .format(TimeFormat::english().twelve_hour(true));
    let mut host = open_times(picker);
    let period = host.find(SPIN, "AM or PM");
    assert_eq!(period.properties.value, "AM");
    // 21:30 is too late.
    assert!(host.act(&period, AccessibilityAction::Increment));
    assert_eq!(at.get(), time(17, 30));
    assert_eq!(host.find(SPIN, "Hour").properties.value, "5");
    assert_eq!(host.find(Group, "Alarm").properties.value, "5:30 PM");
    host.key(KeyCode::Tab);
    host.key(KeyCode::Up);
    assert_eq!(at.get(), time(17, 30));
    host.key(KeyCode::Left);
    host.key(KeyCode::Left);
    host.key(KeyCode::Right);
    host.key(KeyCode::Right);
    type_text(&mut host, "a");
    assert_eq!(at.get(), time(9, 0));
}

#[test]
fn a_date_and_a_time_share_a_range() {
    let day = |day| Date::new(2028, 2, day).unwrap();
    let at = state(DateTime::new(day(11), time(8, 0)));
    let calls = Rc::new(RefCell::new(Vec::new()));
    let log = calls.clone();
    let picker = DateTimePicker::new(at.clone())
        .range(DateTime::new(day(10), time(9, 0))..=DateTime::new(day(12), time(17, 0)))
        .labels("Day", "Hour")
        .on_change(move |at| log.borrow_mut().push(at.to_string()));
    let mut host = Host::new(at_top(picker));
    host.key(KeyCode::Tab);
    host.key(KeyCode::Down);
    // The first day begins at nine.
    assert_eq!(at.get(), DateTime::new(day(10), time(9, 0)));
    host.key(KeyCode::Tab);
    host.key(KeyCode::Down);
    assert_eq!(at.get().time, time(9, 0));
    host.key(KeyCode::Up);
    assert_eq!(at.get(), DateTime::new(day(10), time(9, 1)));
    assert_eq!(
        *calls.borrow(),
        ["2028-02-10 09:00:00", "2028-02-10 09:01:00"]
    );
}

#[test]
fn a_gauge_says_and_shows_its_value() {
    let used = state(20.0_f32);
    let view = Rebuilt::new(used.clone(), |used| {
        VStack::new((
            gauge(GaugeStyle::Linear, used),
            gauge(GaugeStyle::Circular, used),
        ))
    });
    let mut host = Host::new(view);
    let node = host.find(Meter, "Linear");
    assert_eq!((value(&node), &*node.properties.value), (20.0, "20%"));
    let still = host.screen.clone();
    assert!(!host.pipeline.has_visual_animation());
    used.set(90.0);
    host.frame();
    assert!(host.pipeline.has_visual_animation(), "on its way");
    host.tick(60);
    let half = host.screen.clone();
    host.tick(1000);
    assert!(host.screen != half && half != still);
    assert!(!host.pipeline.has_visual_animation());
    assert_eq!(value(&host.find(Meter, "Circular")), 90.0);
}

fn gauge(style: GaugeStyle, used: f32) -> Gauge {
    Gauge::new(used)
        .range(0.0..=100.0)
        .band(80.0..=100.0, Color::RED)
        .label(alloc::format!("{style:?}"))
        .value_text(alloc::format!("{used}%"))
        .style(style)
}

#[test]
fn a_gauge_with_an_empty_range_is_empty() {
    for (value, range) in [(1.0, 5.0..=5.0), (f32::NAN, 0.0..=1.0)] {
        Host::new(Gauge::new(value).range(range));
    }
}

fn press_twice_in_one_frame(host: &mut Host, keycode: KeyCode) {
    let modifiers = KeyModifiers::empty();
    for _ in 0..2 {
        let pressed = Event::Keyboard(KeyEvent::Pressed { keycode, modifiers });
        host.pipeline.handle_event(&pressed);
    }
    host.frame();
    host.tick(1000);
}

#[test]
fn keys_that_come_before_the_next_frame_all_count() {
    let (lower, upper) = (state(0.0), state(100.0));
    let mut host = Host::new(
        RangeSlider::new(lower.clone(), upper.clone())
            .range(0.0..=100.0)
            .step(5.0),
    );
    host.key(KeyCode::Tab);
    press_twice_in_one_frame(&mut host, KeyCode::Right);
    assert_eq!(lower.get(), 10.0);

    let mut host = open_colors(ColorPicker::new(state(Color::RED)));
    let hue = host.find(Slider, "Hue");
    assert!(host.act(&hue, AccessibilityAction::SetValue(0.5)));
    press_twice_in_one_frame(&mut host, KeyCode::PageUp);
    let hue = value(&host.find(Slider, "Hue"));
    assert!((hue - 0.7).abs() < 0.001, "{hue}");
}

#[test]
fn a_value_that_is_no_number_changes_nothing() {
    let (lower, upper) = (state(0.2), state(0.8));
    let mut host = Host::new(RangeSlider::new(lower.clone(), upper.clone()));
    let color = state(Color::RED);
    let mut colors = open_colors(ColorPicker::new(color.clone()).opacity(true));
    for wrong in [f32::NAN, f32::INFINITY] {
        for name in ["Minimum", "Maximum"] {
            let node = host.find(Slider, name);
            host.act(&node, AccessibilityAction::SetValue(wrong));
        }
        assert_eq!((lower.get(), upper.get()), (0.2, 0.8));
        for name in ["Hue", "Saturation", "Brightness", "Opacity"] {
            let node = colors.find(Slider, name);
            colors.act(&node, AccessibilityAction::SetValue(wrong));
            assert_eq!(color.get(), Color::RED, "{name}");
        }
    }
}

#[test]
fn tab_enters_a_control_at_the_part_it_comes_to_first() {
    let (lower, upper) = (state(0.0), state(100.0));
    let mut host = Host::new(VStack::new((
        RangeSlider::new(lower.clone(), upper.clone())
            .range(0.0..=100.0)
            .step(5.0),
        Checkbox::new("Box", state(false)),
    )));
    let back = |host: &mut Host| {
        let mut modifiers = KeyModifiers::empty();
        modifiers.shift = true;
        let keycode = KeyCode::Tab;
        (host.pipeline).handle_event(&Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
        host.frame();
    };
    // From the end, to the last one first.
    back(&mut host);
    back(&mut host);
    host.key(KeyCode::Left);
    assert_eq!((lower.get(), upper.get()), (0.0, 95.0));
    back(&mut host);
    host.key(KeyCode::Right);
    assert_eq!((lower.get(), upper.get()), (5.0, 95.0));
    // Once around.
    for _ in 0..3 {
        host.key(KeyCode::Tab);
    }
    host.key(KeyCode::Right);
    assert_eq!((lower.get(), upper.get()), (10.0, 95.0));
}

#[test]
fn the_first_digit_of_an_hour_does_not_lose_the_minutes() {
    let at = state(time(9, 30));
    let picker = TimePicker::new(at.clone()).range(time(6, 0)..=time(22, 0));
    let mut host = open_times(picker);
    host.key(KeyCode::Tab);
    type_text(&mut host, "21");
    assert_eq!(at.get(), time(21, 30));
}

#[test]
fn a_touchpad_moves_a_column_the_way_a_drag_does() {
    let at = state(time(9, 30));
    let mut host = open_times(TimePicker::new(at.clone()));
    let minutes = host.find(SPIN, "Minute").bounds.center();
    host.press_at(minutes);
    move_to(&mut host, beside(minutes, 0.0, 60.0));
    host.release_at(beside(minutes, 0.0, 60.0));
    let dragged = at.get();
    assert!(dragged < time(9, 30));
    at.set(time(9, 30));
    host.frame();
    host.mouse(MouseEvent::Wheel {
        delta_x: 0.0,
        delta_y: 60.0,
        x: minutes.x,
        y: minutes.y,
        source: ScrollSource::Trackpad,
        phase: crate::event::WheelPhase::Moved,
    });
    host.tick(1000);
    assert_eq!(at.get(), time(9, 28));
}

#[test]
fn a_distance_between_two_steps_keeps_both_values_on_steps() {
    let (lower, upper) = (state(20.0), state(80.0));
    let mut host = Host::new(
        RangeSlider::new(lower.clone(), upper.clone())
            .range(0.0..=100.0)
            .step(5.0)
            .minimum_distance(12.0),
    );
    let node = host.find(Slider, "Minimum");
    host.act(&node, AccessibilityAction::SetValue(100.0));
    assert_eq!((lower.get(), upper.get()), (65.0, 80.0));
    let node = host.find(Slider, "Maximum");
    host.act(&node, AccessibilityAction::SetValue(0.0));
    assert_eq!((lower.get(), upper.get()), (65.0, 80.0));
}

#[test]
fn a_date_time_with_a_range_is_dragged_through() {
    let day = |day| Date::new(2028, 2, day).unwrap();
    let at = state(DateTime::new(day(10), time(12, 30)));
    let picker = DateTimePicker::new(at.clone())
        .range(DateTime::new(day(10), time(9, 0))..=DateTime::new(day(12), time(17, 0)))
        .labels("Day", "Hour");
    let mut host = Host::new(at_top(picker));
    host.click(Button, "Hour");
    let hours = host.find(SPIN, "Hour").bounds.center();
    host.press_at(hours);
    for step in 1..=6 {
        move_to(&mut host, beside(hours, 0.0, step as f32 * 10.0));
    }
    assert_eq!(at.get().time, time(10, 30));
    move_to(&mut host, beside(hours, 0.0, -60.0));
    host.release_at(beside(hours, 0.0, -60.0));
    assert_eq!(at.get().time, time(14, 30));
}

#[test]
fn an_open_picker_can_be_disabled() {
    let enabled = state(true);
    let color = state(Color::RED);
    let shown = color.clone();
    let mut host = Host::new(Rebuilt::new(enabled.clone(), move |enabled| {
        let picker = ColorPicker::new(shown.clone()).enabled(enabled);
        at_top(picker.label("Ink").preset("Blue", Color::BLUE))
    }));
    host.click(Button, "Ink");
    enabled.set(false);
    host.frame();
    for (role, name) in [
        (Slider, "Hue"),
        (Slider, "Saturation"),
        (RadioButton, "Blue"),
    ] {
        let node = host.find(role, name);
        assert!(node.properties.disabled, "{name}");
        host.click_at(node.bounds.center());
    }
    assert_eq!(color.get(), Color::RED);
}

#[test]
fn a_gauge_beyond_its_range_has_the_color_of_the_end() {
    let gauge = |value: f32| {
        Host::new(
            Gauge::new(value)
                .range(0.0..=10.0)
                .band(0.0..=5.0, Color::GREEN)
                .band(5.0..=10.0, Color::RED),
        )
    };
    assert!(gauge(12.0).screen == gauge(10.0).screen);
}

#[test]
fn a_gauge_draws_its_text_within_its_bounds() {
    let gauge = |text: &str| {
        let gauge = Gauge::new(0.5).label("Disk").value_text(text);
        Host::new(HStack::new((
            Spacer::new().frame_width(150.0),
            gauge.frame_width(60.0),
        )))
        .screen
    };
    let (short, long) = (gauge(""), gauge("512 of 1024 gigabytes"));
    let width = 360;
    for (index, (a, b)) in short.iter().zip(&long).enumerate() {
        let x = index % width;
        assert!(a == b || (165..=235).contains(&x), "at {x}");
    }
}

#[test]
fn the_colors_of_a_gauge_touch_each_other() {
    let gauge = Gauge::new(0.0).label("Disk").style(GaugeStyle::Circular);
    let plain = Host::new(gauge.clone());
    let host = Host::new(
        (gauge.band(0.0..=0.5, SystemColor::Success)).band(0.5..=1.0, SystemColor::Error),
    );
    let bounds = host.find(Meter, "Disk").bounds;
    let y = bounds.top() as usize + 3;
    let middle = bounds.center().x as usize;
    for x in middle - 6..middle + 6 {
        let [track, color] = [&plain, &host].map(|host| channels(host.screen[y * 360 + x]));
        let far = (0..3).map(|at| (track[at] - color[at]).abs()).max();
        assert!(far > Some(20), "{track:?} {color:?} at {}", x - middle);
    }
}

fn channels(pixel: u32) -> [i32; 3] {
    [16, 8, 0].map(|shift| (pixel >> shift & 0xFF) as i32)
}

#[test]
fn a_bar_of_colors_has_no_lines_and_keeps_its_thumb_inside() {
    let color = state(Color::RED);
    let mut host = open_colors(ColorPicker::new(color.clone()).opacity(true));
    let bar = host.find(Slider, "Hue").bounds;
    let row = bar.center().y as usize * 360;
    let at = |host: &Host, x: usize| channels(host.screen[row + x]);
    let (left, right) = (bar.left() as usize, bar.right() as usize);
    // The thumb touches the end.
    assert_eq!(at(&host, left + 9), [255, 0, 0]);
    assert_eq!(at(&host, left + 1), [255; 3]);
    assert_eq!(at(&host, left + 16), [255; 3]);
    for x in left + 20..right - 10 {
        let (a, b) = (at(&host, x), at(&host, x + 1));
        let step: i32 = (0..3).map(|at| (a[at] - b[at]).abs()).sum();
        assert!((5..=10).contains(&step), "{a:?} {b:?} at {}", x - left);
    }
    host.click_at(Point::new(bar.right() - 9.0, bar.center().y));
    assert_eq!(host.find(Slider, "Hue").properties.value, "360°");
    assert_eq!(at(&host, right - 2), [255; 3]);
    let opacity = host.find(Slider, "Opacity").bounds;
    host.click_at(Point::new(opacity.left() + 9.0, opacity.center().y));
    assert_eq!(color.get().a, 0.0);
    host.click_at(Point::new(opacity.right() - 9.0, opacity.center().y));
    assert_eq!(color.get().a, 1.0);
}
