use super::steady::{self, Room, widest};
use super::{Control, ControlView, Interaction};
use crate::accessibility::{
    AccessibilityAction, AccessibilityActions, AccessibilityInfo, AccessibilityProperties,
    AccessibilityRange, AccessibilityRole,
};
use crate::color::ColorPalette;
use crate::element::{Element, LayoutConstraints};
use crate::event::KeyCode;
use crate::geometry::{Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::state::{Binding, Listenable, State};
use crate::view::View;
use crate::views::style;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;
use core::ops::RangeInclusive;

const HALF: f32 = 26.0;
const HEIGHT: f32 = 22.0;
const RADIUS: f32 = 6.0;

/// A number that a [`Stepper`] changes: every integer and floating point type.
pub trait StepValue: Copy + PartialEq + PartialOrd + Send + 'static {
    #[doc(hidden)]
    const ONE: Self;
    /// The next value in this direction. Fractions stay multiples of `step`,
    /// counted from `start`, however many steps are taken.
    #[doc(hidden)]
    fn stepped(self, step: Self, start: Option<Self>, up: bool) -> Self;
    /// Whether the two differ by no more than what rounding in `stepped` can
    /// add up to.
    #[doc(hidden)]
    fn is_near(self, other: Self, _start: Option<Self>) -> bool {
        self == other
    }
    /// `step` more or less, not beyond what the type can hold.
    #[doc(hidden)]
    fn offset(self, step: Self, up: bool) -> Self;
    #[doc(hidden)]
    fn to_f32(self) -> f32;
    #[doc(hidden)]
    fn to_f64(self) -> f64;
    /// The nearest value of this type.
    #[doc(hidden)]
    fn from_f64(value: f64) -> Self;
}

macro_rules! integers {
    ($($type:ty),*) => {$(
        impl StepValue for $type {
            const ONE: Self = 1;
            fn stepped(self, step: Self, _start: Option<Self>, up: bool) -> Self {
                self.offset(step, up)
            }
            fn offset(self, step: Self, up: bool) -> Self {
                if up { self.saturating_add(step) } else { self.saturating_sub(step) }
            }
            fn to_f32(self) -> f32 {
                self as f32
            }
            fn to_f64(self) -> f64 {
                self as f64
            }
            fn from_f64(value: f64) -> Self {
                libm::round(value) as Self
            }
        }
    )*};
}
integers!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

macro_rules! fractions {
    ($($type:ty, $floor:path, $ceil:path);*) => {$(
        impl StepValue for $type {
            const ONE: Self = 1.0;
            fn stepped(self, step: Self, start: Option<Self>, up: bool) -> Self {
                let start = start.unwrap_or(0.0);
                let steps = (self - start) / step;
                // A value this close to a step is one. The more steps there are,
                // the less exact is their number.
                let rounding = 2.0 * <$type>::EPSILON * ((self.abs() + start.abs()) / step);
                let slack = rounding.clamp(1e-3, 0.5);
                let next = if up { $floor(steps + slack) + 1.0 } else { $ceil(steps - slack) - 1.0 };
                let value = start + next * step;
                if value.is_finite() { value } else { self }
            }
            fn is_near(self, other: Self, start: Option<Self>) -> bool {
                let size = self.abs() + start.unwrap_or(0.0).abs();
                (self - other).abs() <= 4.0 * <$type>::EPSILON * size
            }
            fn offset(self, step: Self, up: bool) -> Self {
                if up { self + step } else { self - step }
            }
            fn to_f32(self) -> f32 {
                self as f32
            }
            fn to_f64(self) -> f64 {
                f64::from(self)
            }
            fn from_f64(value: f64) -> Self {
                value as Self
            }
        }
    )*};
}
fractions!(f32, libm::floorf, libm::ceilf; f64, libm::floor, libm::ceil);

/// Two buttons that make a number smaller and larger.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let copies = State::new(StateId::new(1), 1);
/// let view = Stepper::new(copies)
///     .range(1..=99)
///     .label(|copies| format!("Copies: {copies}"));
/// ```
///
/// Holding a button down goes on. The up and down arrow keys do the same as the
/// buttons while the stepper has the focus.
#[derive(Clone)]
pub struct Stepper<T: StepValue> {
    value: State<T>,
    step: T,
    range: Option<(T, T)>,
    label: Option<Rc<dyn Fn(T) -> String>>,
    enabled: bool,
    on_change: Option<Rc<dyn Fn(T)>>,
}

impl<T: StepValue> Stepper<T> {
    pub fn new(value: impl Into<Binding<T>>) -> Self {
        Self {
            value: value.into().into_state(),
            step: T::ONE,
            range: None,
            label: None,
            enabled: true,
            on_change: None,
        }
    }

    /// The smallest and the largest value. A button that would leave the range
    /// does nothing.
    pub fn range(mut self, range: RangeInclusive<T>) -> Self {
        self.range = Some((*range.start(), *range.end()));
        self
    }

    /// The change that one press makes, 1 unless set. It has to be positive.
    pub fn step(mut self, step: T) -> Self {
        self.step = step;
        self
    }

    /// Text in front of the buttons, made from the value.
    pub fn label(mut self, label: impl Fn(T) -> String + 'static) -> Self {
        self.label = Some(Rc::new(label));
        self
    }

    /// Called with the new value when the user changes it.
    pub fn on_change(mut self, callback: impl Fn(T) + 'static) -> Self {
        self.on_change = Some(Rc::new(callback));
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// The value after a step, if there is another one.
    fn next(&self, up: bool) -> Option<T> {
        let value = self.value.get();
        let next = value.stepped(self.step, self.range.map(|(start, _)| start), up);
        let next = match self.range {
            Some((start, _)) if next < start => start,
            Some((_, end)) if next > end => end,
            _ => next,
        };
        // Not in the other direction, which limits could lead to.
        (if up { next > value } else { next < value }).then_some(next)
    }

    /// The width of the label with the values that the range allows, or the first
    /// of them and the last one if there are many.
    fn widest_label(&self, width: &dyn Fn(&str) -> f32) -> f32 {
        const MOST: usize = 64;
        let (Some(label), Some((start, end))) = (&self.label, self.range) else {
            return 0.0;
        };
        let mut next = Some(start);
        let steps = core::iter::from_fn(|| {
            let value = next.take()?;
            let after = value.stepped(self.step, Some(start), true);
            next = (after > value && after < end).then_some(after);
            Some(value)
        });
        let values = steps.take(MOST).chain([end]);
        widest(values, |value| label(value), width).map_or(0.0, |(_, room)| room)
    }

    /// Whether both write the same after a number.
    fn writes_as(&self, other: &Self, value: T, text: &str) -> bool {
        self.range == other.range
            && self.step == other.step
            && match (&self.label, &other.label) {
                (None, None) => true,
                (Some(own), Some(other)) => Rc::ptr_eq(own, other) || other(value) == text,
                _ => false,
            }
    }

    pub(super) fn step_to(&self, up: bool) -> bool {
        let Some(value) = self.next(up) else {
            return false;
        };
        self.value.set(value);
        if let Some(callback) = &self.on_change {
            callback(value);
        }
        true
    }
}

impl<T: StepValue> View for Stepper<T> {
    fn create_element(&self) -> Box<dyn Element> {
        self.control_element()
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.value]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl<T: StepValue> ControlView for Stepper<T> {
    type Control = StepperControl<T>;

    fn control(&self) -> StepperControl<T> {
        let value = self.value.get();
        StepperControl {
            label: (self.label.as_ref()).map_or_else(String::new, |label| label(value)),
            value,
            can_step: [self.next(false).is_some(), self.next(true).is_some()],
            view: self.clone(),
            width: 0.0,
            room: Room::default(),
            most: (0, 0.0),
        }
    }

    fn enabled(&self) -> bool {
        self.enabled
    }
}

pub(crate) struct StepperControl<T: StepValue> {
    view: Stepper<T>,
    value: T,
    label: String,
    /// Down and up.
    can_step: [bool; 2],
    width: f32,
    /// For the widest label.
    room: Room,
    /// The widest label so far, for a stepper without a range, and the fonts it
    /// was measured with.
    most: (usize, f32),
}

impl<T: StepValue> Control for StepperControl<T> {
    fn measure(&mut self, constraints: LayoutConstraints) -> Size {
        let view = &self.view;
        let room = self.room.in_control(|width| view.widest_label(width));
        let own = steady::width(&self.label, style::CONTROL_FONT_SIZE);
        let fonts = crate::graphics::text_font_revision();
        let most = if self.most.0 == fonts {
            self.most.1
        } else {
            0.0
        };
        self.most = (fonts, own.max(most));
        let label = room.max(self.most.1);
        let gap = if label > 0.0 { style::CONTROL_GAP } else { 0.0 };
        let buttons = 2.0 * HALF;
        // The buttons stay at the end of a row that is wider.
        let width = (label + gap + buttons).max(constraints.min_width);
        let width = width.min(constraints.max_width).max(buttons);
        self.width = width;
        Size::new(width, style::control_height())
    }

    fn paint(&self, ctx: &mut PaintContext, bounds: Rect, state: &Interaction) {
        let palette = ColorPalette::current();
        let left = bounds.right() - 2.0 * HALF;
        let size = style::CONTROL_FONT_SIZE;
        let label = steady::fitting(&self.label, size, left - style::CONTROL_GAP - bounds.left());
        let y = bounds.top() + style::control_text_y(bounds.size.height, size);
        let color = state.text_color(&palette);
        steady::draw(ctx, Point::new(bounds.left(), y), &label, color, size);

        let top = bounds.top() + (bounds.size.height - HEIGHT) / 2.0;
        let whole = Rect::from_xywh(left, top, 2.0 * HALF, HEIGHT);
        ctx.push_rounded_clip(whole, RADIUS);
        for (index, can_step) in self.can_step.into_iter().enumerate() {
            let half = Rect::from_xywh(left + index as f32 * HALF, top, HALF, HEIGHT);
            let state = Interaction {
                enabled: state.enabled && can_step,
                ..*state
            };
            // A press belongs to the half that it is in, at any height.
            let reach = Rect::from_xywh(half.left(), bounds.top(), HALF, bounds.size.height);
            ctx.fill_rect(half, state.face(&palette, reach));
            let center = Point::new(half.left() + HALF / 2.0, half.top() + HEIGHT / 2.0);
            let color = state.text_color(&palette);
            // The sign gets smaller under a press, and swings back.
            let is_under = reach.contains(state.give_at);
            let arm = 5.0 - if is_under { 1.5 * state.give } else { 0.0 };
            let bar =
                |w: f32, h: f32| Rect::from_xywh(center.x - w / 2.0, center.y - h / 2.0, w, h);
            ctx.fill_rect(bar(2.0 * arm, 1.5), color);
            if index == 1 {
                // Above and below the other bar, as the color may be translucent.
                for y in [center.y - arm, center.y + 0.75] {
                    ctx.fill_rect(Rect::from_xywh(center.x - 0.75, y, 1.5, arm - 0.75), color);
                }
            }
        }
        let line = Rect::from_xywh(left + HALF - 0.5, top + 4.0, 1.0, HEIGHT - 8.0);
        ctx.fill_rect(line, palette.text_primary().with_opacity(0.14));
        ctx.pop_clip();
        if state.focus_ring {
            let ring = Rect::from_xywh(left - 2.0, top - 2.0, 2.0 * HALF + 4.0, HEIGHT + 4.0);
            style::keyboard_focus(ctx, ring, RADIUS + 2.0, None);
        }
    }

    fn activate(&mut self, at: Option<Point>) {
        let Some(at) = at else {
            // Space does not say in which direction.
            return;
        };
        let left = self.width - 2.0 * HALF;
        if at.x >= left {
            self.view.step_to(at.x >= left + HALF);
        }
    }

    fn key(&mut self, key: KeyCode) -> bool {
        match key {
            KeyCode::Up => self.view.step_to(true),
            KeyCode::Down => self.view.step_to(false),
            _ => return false,
        };
        true
    }

    fn repeats(&self) -> bool {
        true
    }

    fn gives_way(&self) -> bool {
        true
    }

    fn accessibility(&self) -> AccessibilityInfo {
        let mut properties = AccessibilityProperties::new(AccessibilityRole::Stepper)
            .label(self.label.as_str())
            .actions(AccessibilityActions::ADJUST);
        let (min, max) = self.view.range.map_or((f32::MIN, f32::MAX), |(min, max)| {
            (min.to_f32(), max.to_f32())
        });
        properties.range = Some(AccessibilityRange {
            value: self.value.to_f32(),
            min,
            max,
            step: self.view.step.to_f32(),
        });
        properties.into()
    }

    fn act(&mut self, _part: u32, action: &AccessibilityAction) -> bool {
        match action {
            AccessibilityAction::Increment => self.view.step_to(true),
            AccessibilityAction::Decrement => self.view.step_to(false),
            _ => false,
        }
    }

    fn replace(&mut self, new: Self) -> bool {
        let mut changed =
            self.value != new.value || self.label != new.label || self.can_step != new.can_step;
        let same = self.view.writes_as(&new.view, self.value, &self.label);
        let old = core::mem::replace(self, new);
        self.width = old.width;
        if same {
            (self.room, self.most) = (old.room, old.most);
        } else {
            changed = true;
        }
        changed
    }
}
