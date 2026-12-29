use crate::element::{ComponentElement, Element};
use crate::state::{Binding, Listenable, State, generate_state_id};
use crate::view::View;
use crate::views::{StepValue, TextField};
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use core::any::Any;
use core::fmt::Display;
use core::ops::RangeInclusive;
use core::str::FromStr;

/// Type a number.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let size = State::new(StateId::new(1), 12.5);
/// let view = HStack::new((
///     NumberField::new(size.clone()).range(1.0..=96.0).step(0.5),
///     Stepper::new(size).range(1.0..=96.0).step(0.5),
/// ));
/// ```
///
/// The value changes while typing, as long as what is there is a number within
/// the range. Enter and leaving the field bring a number to the range, and
/// anything else back to the value. The up and down arrow keys take a step.
/// Full-width digits, as Japanese input methods write them, are numbers too.
#[derive(Clone)]
pub struct NumberField<T: StepValue + Display + FromStr> {
    number: Number<T>,
    field: TextField,
}

#[derive(Clone)]
struct Number<T: StepValue + Display + FromStr> {
    value: State<T>,
    range: Option<(T, T)>,
    step: T,
    decimals: Option<usize>,
    on_change: Option<Rc<dyn Fn(T)>>,
}

impl<T: StepValue + Display + FromStr> NumberField<T> {
    pub fn new(value: impl Into<Binding<T>>) -> Self {
        Self {
            number: Number {
                value: value.into().into_state(),
                range: None,
                step: T::ONE,
                decimals: None,
                on_change: None,
            },
            field: TextField::new(State::new(generate_state_id(), String::new())),
        }
    }

    /// The smallest and the largest value.
    pub fn range(mut self, range: RangeInclusive<T>) -> Self {
        self.number.range = Some((*range.start(), *range.end()));
        self
    }

    /// The change that an arrow key makes, 1 unless set. It has to be positive.
    pub fn step(mut self, step: T) -> Self {
        self.number.step = step;
        self
    }

    /// Show this many digits after the decimal point, and round to them. As many
    /// as are needed unless set.
    pub fn decimals(mut self, digits: usize) -> Self {
        self.number.decimals = Some(digits);
        self
    }

    /// Called with the new value when the user changes it.
    pub fn on_change(mut self, callback: impl Fn(T) + 'static) -> Self {
        self.number.on_change = Some(Rc::new(callback));
        self
    }

    /// Called when Enter is pressed, after the value was set.
    pub fn on_submit(mut self, callback: impl Fn() + 'static) -> Self {
        self.field = self.field.on_submit(callback);
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.field = self.field.enabled(enabled);
        self
    }
}

impl<T: StepValue + Display + FromStr> View for NumberField<T> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            Box::new(view.field.clone().number(Rc::new(view.number.clone())))
        }))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The number that a text field edits.
pub(super) trait NumberText {
    /// The value as it is shown.
    fn text(&self) -> String;
    /// While typing: set the value if this is one.
    fn edit(&self, text: &str);
    /// After typing: set the nearest value.
    fn commit(&self, text: &str);
    fn step(&self, up: bool);
    fn listenable(&self) -> &dyn Listenable;
}

impl<T: StepValue + Display + FromStr> Number<T> {
    fn set(&self, value: T) {
        if self.value.get() != value {
            self.value.set(value);
            if let Some(callback) = &self.on_change {
                callback(value);
            }
        }
    }

    fn within(&self, value: T) -> T {
        match self.range {
            Some((start, _)) if value < start => start,
            Some((_, end)) if value > end => end,
            _ => value,
        }
    }

    fn parse(&self, text: &str) -> Option<T> {
        let mut value: T = plain(text).parse().ok()?;
        if let Some(digits) = self.decimals {
            value = alloc::format!("{value:.digits$}").parse().ok()?;
        }
        // Neither infinite nor no number at all.
        value.to_f32().is_finite().then_some(value)
    }
}

impl<T: StepValue + Display + FromStr> NumberText for Number<T> {
    fn text(&self) -> String {
        let value = self.value.get();
        if let Some(digits) = self.decimals {
            return alloc::format!("{value:.digits$}");
        }
        // Steps of 0.1 lead to values such as 0.30000001.
        let step = self.step.to_string();
        let digits = step.split_once('.').map_or(0, |(_, digits)| digits.len());
        let short = alloc::format!("{value:.digits$}");
        let is_near = short.parse::<T>().is_ok_and(|near| {
            let (near, value) = (near.to_f32(), value.to_f32());
            (near - value).abs() <= value.abs() * 1e-6
        });
        if is_near { short } else { value.to_string() }
    }

    fn edit(&self, text: &str) {
        if let Some(value) = self.parse(text)
            && self.within(value) == value
        {
            self.set(value);
        }
    }

    fn commit(&self, text: &str) {
        if let Some(value) = self.parse(text) {
            self.set(self.within(value));
        }
    }

    fn step(&self, up: bool) {
        let value = self.value.get();
        let start = self.range.map(|(start, _)| start);
        self.set(self.within(value.stepped(self.step, start, up)));
    }

    fn listenable(&self) -> &dyn Listenable {
        &self.value
    }
}

/// The digits, point and sign that were meant.
fn plain(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32),
            '．' | '。' => Some('.'),
            '－' | 'ー' | '−' => Some('-'),
            '＋' => Some('+'),
            c if c.is_whitespace() => None,
            c => Some(c),
        })
        .collect()
}
