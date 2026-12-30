//! Controls that draw themselves and share how they take input: a click, a tap,
//! the keyboard and assistive technology all lead to the same action.

mod calendar;
mod checkbox;
mod date;
pub(crate) mod disclosure;
#[cfg(test)]
mod motion_tests;
mod picker;
pub(crate) mod spinner;
mod stepper;
#[cfg(test)]
mod tests;

pub use calendar::{Calendar, DatePicker};
pub use checkbox::Checkbox;
pub use date::{CalendarFormat, Date};
pub use disclosure::DisclosureGroup;
pub use picker::{Picker, PickerStyle};
pub use spinner::Spinner;
pub use stepper::{StepValue, Stepper};

use crate::accessibility::{AccessibilityAction, AccessibilityActions, AccessibilityInfo};
use crate::animation::Animated;
use crate::color::{Color, ColorPalette};
use crate::element::{
    Element, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::environment::{EnvironmentKey, IsEnabled};
use crate::event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, Phase};
use crate::geometry::{EdgeInsets, Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::view::View;
use crate::views::motion;
use crate::views::press::PressSources;
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::any::Any;
use core::time::Duration;

/// How long a press lasts before it repeats, and how often it does then.
const REPEAT_DELAY: Duration = Duration::from_millis(420);
const REPEAT_INTERVAL: Duration = Duration::from_millis(70);

/// What the user is doing with a control.
#[derive(Clone, Copy, Default)]
pub(crate) struct Interaction {
    /// Where the pointer is.
    pub hovered: Option<Point>,
    /// Where the control is held down.
    pub pressed: Option<Point>,
    /// How far the control gives way, and where it does. From 0 to 1, and a
    /// little below 0 while it springs back.
    pub give: f32,
    pub give_at: Point,
    pub focus_ring: bool,
    pub enabled: bool,
}

impl Interaction {
    /// Text in this control.
    fn text_color(&self, palette: &ColorPalette) -> Color {
        if self.enabled {
            palette.text_primary()
        } else {
            palette.text_tertiary()
        }
    }

    /// The face of something small to press, such as an empty check box.
    pub(crate) fn face(&self, palette: &ColorPalette, bounds: Rect) -> Color {
        let is_in = |at: Option<Point>| at.is_some_and(|at| bounds.contains(at));
        let strength = match (self.enabled, is_in(self.pressed), is_in(self.hovered)) {
            (false, ..) => 0.05,
            (_, true, _) => 0.18,
            (_, _, true) => 0.12,
            _ => 0.08,
        };
        palette.text_primary().with_opacity(strength)
    }

    /// The color of something chosen.
    fn accent(&self, palette: &ColorPalette) -> Color {
        let primary = palette.primary();
        if !self.enabled {
            super::style::disabled_accent(primary)
        } else if self.pressed.is_some() {
            primary.darken(0.06)
        } else {
            primary
        }
    }
}

/// The part of a control that differs from the others.
pub(crate) trait Control: Any {
    fn measure(&mut self, constraints: LayoutConstraints) -> Size;

    fn paint(&self, ctx: &mut PaintContext, bounds: Rect, state: &Interaction);

    /// Act on a click or a tap at a point, or on Space without one.
    fn activate(&mut self, at: Option<Point>);

    /// Take a key other than those that activate.
    fn key(&mut self, _key: KeyCode) -> bool {
        false
    }

    /// Whether holding the pointer down acts at once, and again and again.
    fn repeats(&self) -> bool {
        false
    }

    /// Whether this gives way under a press, as told by [`Interaction::give`].
    fn gives_way(&self) -> bool {
        false
    }

    fn accessibility(&self) -> AccessibilityInfo;

    fn act(&mut self, _part: u32, action: &AccessibilityAction) -> bool {
        let activates = *action == AccessibilityAction::Activate;
        if activates {
            self.activate(None);
        }
        activates
    }

    /// Whether this needs time.
    fn is_moving(&self) -> bool {
        false
    }

    /// Return whether anything looks different.
    fn advance(&mut self, _elapsed: Option<Duration>) -> bool {
        false
    }

    /// Take over a new description. Return whether anything looks different.
    fn replace(&mut self, new: Self) -> bool
    where
        Self: Sized;
}

/// A view that shows a [`Control`].
pub(crate) trait ControlView: View + Clone {
    type Control: Control;

    fn control(&self) -> Self::Control;

    fn enabled(&self) -> bool {
        true
    }

    fn control_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| ControlRenderObject::new(view.control(), view.enabled()),
            |object, view| {
                let changed = (object.control.as_mut() as &mut dyn Any)
                    .downcast_mut::<Self::Control>()
                    .is_some_and(|control| control.replace(view.control()));
                let enabled = view.enabled() && IsEnabled::current();
                if changed {
                    object.remeasure();
                }
                if core::mem::replace(&mut object.enabled, enabled) != enabled {
                    object.release();
                } else if !changed {
                    return UpdateResult::NoChange;
                }
                UpdateResult::Updated
            },
            |_| Vec::new(),
        ))
    }
}

pub(crate) struct ControlRenderObject {
    control: Box<dyn Control>,
    enabled: bool,
    size: Size,
    constraints: Option<LayoutConstraints>,
    /// What it shows now takes more or less room than it has.
    has_outgrown: bool,
    hovered: Option<Point>,
    /// Where the pointer or a finger was last while the control is held.
    held_at: Point,
    pressed: PressSources,
    give: Animated<f32>,
    /// How long a press that repeats still waits.
    repeat_in: Option<Duration>,
    activation_key: Option<KeyCode>,
    focused: bool,
    pub(crate) focus_ring: bool,
}

impl ControlRenderObject {
    fn new(control: impl Control, enabled: bool) -> Self {
        Self {
            control: Box::new(control),
            enabled: enabled && IsEnabled::current(),
            size: Size::ZERO,
            constraints: None,
            has_outgrown: false,
            hovered: None,
            held_at: Point::ZERO,
            pressed: PressSources::default(),
            give: Animated::new(0.0),
            repeat_in: None,
            activation_key: None,
            focused: false,
            focus_ring: false,
        }
    }

    pub(crate) fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub(crate) fn is_focused(&self) -> bool {
        self.focused && self.enabled
    }

    pub(crate) fn set_focused(&mut self, focused: bool) {
        self.focused = focused && self.enabled;
        if !self.focused {
            self.activation_key = None;
        }
    }

    fn release(&mut self) {
        self.hovered = None;
        self.pressed = PressSources::default();
        self.follow_press();
        self.repeat_in = None;
        self.set_focused(false);
    }

    fn follow_press(&mut self) {
        if self.control.gives_way() {
            let pressed = self.pressed.is_pressed();
            let give = if pressed { 1.0 } else { 0.0 };
            let press = motion::press_animation(pressed);
            motion::move_to(&mut self.give, give, Some(press));
        }
    }

    pub(crate) fn set_touch_pressed(&mut self, id: u64, at: Point, pressed: bool) {
        if pressed {
            self.held_at = at;
        }
        self.pressed.set_touch(id, pressed && self.enabled);
        self.follow_press();
    }

    fn remeasure(&mut self) {
        if let Some(constraints) = self.constraints {
            self.has_outgrown |= self.control.measure(constraints) != self.size;
        }
    }

    /// Act on a tap.
    pub(crate) fn tap(&mut self, at: Point) {
        if self.enabled {
            self.control.activate(Some(at));
        }
    }

    /// Whether the key belongs to this control.
    pub(crate) fn handle_keyboard(&mut self, event: KeyEvent) -> bool {
        if !self.enabled {
            return false;
        }
        let plain =
            |modifiers: KeyModifiers| !modifiers.control && !modifiers.alt && !modifiers.super_key;
        match event {
            KeyEvent::Pressed {
                keycode: key @ (KeyCode::Enter | KeyCode::Space),
                modifiers,
            } if plain(modifiers) => {
                if self.activation_key.is_none() {
                    self.activation_key = Some(key);
                    self.control.activate(None);
                }
                true
            }
            KeyEvent::Released {
                keycode: key @ (KeyCode::Enter | KeyCode::Space),
                ..
            } => {
                if self.activation_key == Some(key) {
                    self.activation_key = None;
                }
                true
            }
            KeyEvent::Char {
                c: ' ' | '\r' | '\n',
            } => true,
            KeyEvent::Pressed { keycode, modifiers } if plain(modifiers) => {
                self.control.key(keycode)
            }
            _ => false,
        }
    }

    pub(crate) fn handle_mouse(&mut self, event: &MouseEvent) -> bool {
        let handled = self.enabled && self.take_mouse(event);
        self.follow_press();
        handled
    }

    fn take_mouse(&mut self, event: &MouseEvent) -> bool {
        let at = |x: &i32, y: &i32| Point::new(*x as f32, *y as f32);
        match event {
            MouseEvent::Entered { x, y } | MouseEvent::Moved { x, y } => {
                self.hovered = Some(at(x, y));
                if self.pressed.is_mouse_pressed() {
                    self.held_at = at(x, y);
                }
            }
            MouseEvent::Exited { .. } => {
                self.hovered = None;
                self.pressed.set_mouse(false);
                self.repeat_in = None;
            }
            MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x,
                y,
                ..
            } => {
                self.held_at = at(x, y);
                self.pressed.set_mouse(true);
                if self.control.repeats() {
                    self.control.activate(Some(self.held_at));
                    self.repeat_in = Some(REPEAT_DELAY);
                }
            }
            MouseEvent::ButtonCancelled {
                button: MouseButton::Left,
                ..
            } => {
                self.pressed.set_mouse(false);
                self.repeat_in = None;
            }
            MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x,
                y,
                ..
            } => {
                let pressed = self.pressed.is_mouse_pressed();
                self.pressed.set_mouse(false);
                self.repeat_in = None;
                if pressed && !self.control.repeats() && self.hit_test(at(x, y)) {
                    self.control.activate(Some(at(x, y)));
                }
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn needs_press_ticks(&self) -> bool {
        self.repeat_in.is_some()
    }

    /// Repeat a press that lasts. Return whether anything happened.
    pub(crate) fn advance_press(&mut self, elapsed: Duration) -> bool {
        let Some(wait) = &mut self.repeat_in else {
            return false;
        };
        if elapsed < *wait {
            *wait -= elapsed;
            return false;
        }
        // At most once a frame, so that a late one does not lead to a burst.
        *wait = REPEAT_INTERVAL;
        self.control.activate(Some(self.held_at));
        true
    }
}

impl ElementRenderObject for ControlRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_visual_animation(&self) -> bool {
        self.control.is_moving() || self.give.is_active()
    }

    fn advance_visual_animation(&mut self, elapsed: Duration) -> bool {
        let moved = self.control.advance(Some(elapsed));
        self.give.advance(elapsed) || moved
    }

    fn finish_visual_animation(&mut self) -> bool {
        let moved = self.control.advance(None);
        self.give.finish() || moved
    }

    fn update_needs_layout(&self) -> bool {
        self.has_outgrown
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.constraints = Some(constraints);
        self.has_outgrown = false;
        self.size = self.control.measure(constraints);
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {}

    fn paint(&self, ctx: &mut PaintContext, origin: Point) -> bool {
        let bounds = Rect::from_xywh(origin.x, origin.y, self.size.width, self.size.height);
        let place = |at: Point| Point::new(at.x + origin.x, at.y + origin.y);
        let state = Interaction {
            hovered: self.hovered.map(place),
            pressed: self.pressed.is_pressed().then(|| place(self.held_at)),
            give: self.give.value(),
            give_at: place(self.held_at),
            focus_ring: self.focus_ring && self.focused,
            enabled: self.enabled,
        };
        self.control.paint(ctx, bounds, &state);
        true
    }

    fn paint_outsets(&self) -> EdgeInsets {
        // The focus ring.
        EdgeInsets::all(4.0)
    }

    fn handle_event(&mut self, event: &Event, phase: Phase) -> bool {
        match event {
            Event::Mouse(event) if phase == Phase::Target => self.handle_mouse(event),
            _ => false,
        }
    }

    fn accessibility(&self) -> Option<AccessibilityInfo> {
        let mut info = self.control.accessibility();
        info.properties.disabled = !self.enabled;
        for part in &mut info.parts {
            part.properties.disabled |= !self.enabled;
        }
        info.properties.actions = info.properties.actions.union(AccessibilityActions::FOCUS);
        Some(info)
    }

    fn perform_accessibility_action(&mut self, part: u32, action: &AccessibilityAction) -> bool {
        self.enabled && self.control.act(part, action)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// A rectangle with its size multiplied, around the same center.
pub(crate) fn scaled(rect: Rect, scale: f32) -> Rect {
    if scale == 1.0 {
        return rect;
    }
    let center = rect.center();
    let size = Size::new(rect.size.width * scale, rect.size.height * scale);
    let left = center.x - size.width / 2.0;
    Rect::new(Point::new(left, center.y - size.height / 2.0), size)
}

/// A line of text at a point, in the middle of `height`.
pub(crate) fn draw_label(
    ctx: &mut PaintContext,
    x: f32,
    top: f32,
    height: f32,
    text: &str,
    color: Color,
) {
    if !text.is_empty() {
        let size = super::style::CONTROL_FONT_SIZE;
        let y = top + super::style::control_text_y(height, size);
        ctx.draw_text(Point::new(x, y), text, color, size);
    }
}

pub(crate) fn label_width(text: &str) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let size = super::style::CONTROL_FONT_SIZE;
    crate::graphics::TextMeasure::new(text, size).size(text).0 as f32
}

/// The label as far as it fits.
pub(crate) fn fitting(text: &str, room: f32) -> alloc::string::String {
    let measure = crate::graphics::TextMeasure::new(text, super::style::CONTROL_FONT_SIZE);
    super::text_fit::shorten(text, &measure, room, super::Truncation::Tail)
}
