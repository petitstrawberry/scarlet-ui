//! ValueControl View - a number that is dragged, with a look of its own

use super::StepValue;
use super::host::{Behaviour, HostRenderObject};
use crate::accessibility::{
    AccessibilityAction, AccessibilityActions, AccessibilityProperties, AccessibilityRange,
    AccessibilityRole,
};
use crate::after_update::after_update;
use crate::element::{ChildViews, Element, RenderElement, UpdateResult};
use crate::environment::{EnvironmentKey, IsEnabled};
use crate::event::{
    DragEvent, DragGesture, GestureInput, GesturePhase, GestureSpec, KeyCode, KeyEvent,
    KeyModifiers, PointerKind, TapEvent, TouchDragAxis,
};
use crate::geometry::{Point, Size};
use crate::state::{Binding, Listenable};
use crate::view::View;
use crate::views::Drawing;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;
use core::ops::RangeInclusive;

/// A control for a number in a range, of which you only write how it looks: a
/// knob, a fader, a wheel to turn.
///
/// It handles the mouse and a finger, the keys, the focus, being disabled, and
/// what assistive technology reads and changes.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let balance = State::new(StateId::new(1), 0.5_f32);
/// let knob = ValueControl::new(balance, 0.0..=1.0)
///     .drag(DragMapping::vertical(120.0))
///     .reset_to(0.5)
///     .content(|state| {
///         let shown = (state.fraction as f32, state.dragging);
///         Drawing::of(shown, |ctx, size, &(fraction, dragging)| {
///             let center = Point::new(size.width / 2.0, size.height / 2.0);
///             let palette = ColorPalette::current();
///             let color = if dragging { palette.primary() } else { palette.text_primary() };
///             // Three quarters of a circle, open at the bottom.
///             ctx.stroke_arc(center, 13.0, 2.36, 4.71 * fraction, 3.0, color);
///         })
///     })
///     .frame(32.0, 32.0)
///     .accessibility_label("Balance");
/// # knob.create_element();
/// ```
///
/// | Input | What it does |
/// | --- | --- |
/// | Dragging | Changes the value as [`drag`](Self::drag) says, with Shift ten times finer |
/// | Up, Right, Down, Left | One [`step`](Self::step), with Shift one [`fine_step`](Self::fine_step) |
/// | Page Up, Page Down | Ten steps |
/// | Home, End | The ends of the range |
/// | Double click or tap | What [`reset_to`](Self::reset_to) or [`reset_with`](Self::reset_with) says |
/// | Escape while dragging | Brings the old value back |
///
/// The wheel scrolls what is around the control. A range that is empty or not a
/// number shows as its beginning, and input does nothing.
#[derive(Clone)]
pub struct ValueControl<T: StepValue> {
    config: Rc<Config<T>>,
}

type ToFraction<T> = Rc<dyn Fn(T) -> f64>;
type ToValue<T> = Rc<dyn Fn(f64) -> T>;
type Restore = Box<dyn FnOnce()>;

#[derive(Clone)]
struct Config<T: StepValue> {
    value: Binding<T>,
    start: T,
    end: T,
    step: Option<T>,
    fine_step: Option<T>,
    snap: Option<T>,
    scale: Option<(ToFraction<T>, ToValue<T>)>,
    mapping: DragMapping,
    hit_area: Option<Rc<dyn Fn(Point, Size) -> bool>>,
    reset: Option<Reset<T>>,
    map_key: Option<Rc<dyn Fn(KeyCode, KeyModifiers, T) -> Option<ValueKey<T>>>>,
    write: Option<Rc<dyn Fn(T)>>,
    save: Option<Rc<dyn Fn() -> Restore>>,
    on_change: Option<Rc<dyn Fn(T)>>,
    on_edit: Option<Rc<dyn Fn(EditPhase)>>,
    enabled: bool,
    text: Option<Rc<dyn Fn(T) -> String>>,
    content: Option<Rc<dyn Fn(ValueControlState<T>) -> Box<dyn View>>>,
}

#[derive(Clone)]
enum Reset<T> {
    To(T),
    With(Rc<dyn Fn()>),
}

/// What the content of a [`ValueControl`] shows.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ValueControlState<T> {
    /// The value, within the range.
    pub value: T,
    /// Where the value is in the range, from 0 to 1.
    pub fraction: f64,
    pub dragging: bool,
    /// Whether the pointer is over the control. During a drag this stays as it
    /// was at the beginning.
    pub hovered: bool,
    pub focused: bool,
    /// Whether the focus has to be seen, because it came from the keyboard.
    pub focus_ring: bool,
    pub enabled: bool,
}

/// The beginning and the end of changes that belong together. See
/// [`ValueControl::on_edit`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditPhase {
    Started,
    Ended,
    /// The value is what it was at the beginning.
    Cancelled,
}

/// What a key does to a [`ValueControl`]. See [`ValueControl::map_key`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum ValueKey<T> {
    /// Set a value. It is kept within the range.
    Set(T),
    /// Do what a double click does.
    Reset,
    /// Do nothing, but let nobody else have the key.
    Ignore,
}

/// How the movement of a drag becomes a value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragMapping {
    kind: Mapping,
    vertical: bool,
    fine: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mapping {
    /// The way for the whole range.
    Travel(f32),
    /// What is left out at the lower and at the upper end.
    Track(f32, f32),
}

impl DragMapping {
    const fn new(kind: Mapping, vertical: bool) -> Self {
        Self {
            kind,
            vertical,
            fine: 0.1,
        }
    }

    /// Up is more. The whole range takes `travel` logical pixels, and the drag
    /// can begin anywhere.
    pub const fn vertical(travel: f32) -> Self {
        Self::new(Mapping::Travel(travel), true)
    }

    /// Right is more.
    pub const fn horizontal(travel: f32) -> Self {
        Self::new(Mapping::Travel(travel), false)
    }

    /// The value is where the pointer is. The upper end is `top` pixels below
    /// the upper edge of the control, and the lower end `bottom` pixels above
    /// the lower edge. A press or a tap sets the value at once.
    pub const fn vertical_track(top: f32, bottom: f32) -> Self {
        Self::new(Mapping::Track(bottom, top), true)
    }

    /// The same from left to right.
    pub const fn horizontal_track(leading: f32, trailing: f32) -> Self {
        Self::new(Mapping::Track(leading, trailing), false)
    }

    /// How much of the movement counts while Shift is down, a tenth unless set.
    /// 1 turns this off. It has no effect on a track.
    pub const fn fine(mut self, factor: f64) -> Self {
        self.fine = factor;
        self
    }

    /// How far a point is towards more.
    fn along(&self, at: Point) -> f32 {
        if self.vertical { -at.y } else { at.x }
    }

    fn is_track(&self) -> bool {
        matches!(self.kind, Mapping::Track(..))
    }

    /// Where a point is on a track, from 0 to 1.
    fn on_track(&self, at: Point, size: Size) -> Option<f64> {
        let Mapping::Track(lower, upper) = self.kind else {
            return None;
        };
        let (length, from_lower) = if self.vertical {
            (size.height, size.height - at.y)
        } else {
            (size.width, at.x)
        };
        let length = length - lower - upper;
        let fraction = f64::from(from_lower - lower) / f64::from(length);
        (length > 0.0 && !fraction.is_nan()).then(|| fraction.clamp(0.0, 1.0))
    }

    fn gestures(&self) -> [GestureSpec; 2] {
        let axis = if self.vertical {
            TouchDragAxis::Vertical
        } else {
            TouchDragAxis::Horizontal
        };
        let drag = DragGesture::new().minimum_distance(0.0).axis(axis);
        // On a track, every tap means something.
        let count = if self.is_track() { 1 } else { 2 };
        [GestureSpec::Drag(drag), GestureSpec::Tap { count }]
    }
}

impl Default for DragMapping {
    fn default() -> Self {
        Self::vertical(120.0)
    }
}

impl<T: StepValue> ValueControl<T> {
    /// A control for `value` within `range`. A value outside is shown at the
    /// nearest end. Showing it does not change it.
    pub fn new(value: impl Into<Binding<T>>, range: RangeInclusive<T>) -> Self {
        let config = Config {
            value: value.into(),
            start: *range.start(),
            end: *range.end(),
            step: None,
            fine_step: None,
            snap: None,
            scale: None,
            mapping: DragMapping::default(),
            hit_area: None,
            reset: None,
            map_key: None,
            write: None,
            save: None,
            on_change: None,
            on_edit: None,
            enabled: true,
            text: None,
            content: None,
        };
        Self {
            config: Rc::new(config),
        }
    }

    fn with(mut self, change: impl FnOnce(&mut Config<T>)) -> Self {
        change(Rc::make_mut(&mut self.config));
        self
    }

    /// The change that an arrow key or assistive technology makes. A hundredth
    /// of the range unless set, and 1 for integers.
    pub fn step(self, step: T) -> Self {
        self.with(|config| config.step = Some(step))
    }

    /// The change that an arrow key makes with Shift. A tenth of the step
    /// unless set, and 1 for integers.
    pub fn fine_step(self, step: T) -> Self {
        self.with(|config| config.fine_step = Some(step))
    }

    /// Allow only values that are a whole number of steps from the start of the
    /// range. Keys then change the value by this much at least.
    pub fn snap(self, step: T) -> Self {
        self.with(|config| config.snap = Some(step))
    }

    /// Place the values unevenly, for example loudness in decibels.
    /// `to_fraction` gives 0 to 1 and `to_value` undoes it. Both have to rise,
    /// or stay level, from one end to the other.
    ///
    /// Without a [`step`](Self::step), keys then go a hundredth of the way, but
    /// with integers still 1.
    pub fn scale(
        self,
        to_fraction: impl Fn(T) -> f64 + 'static,
        to_value: impl Fn(f64) -> T + 'static,
    ) -> Self {
        self.with(|config| config.scale = Some((Rc::new(to_fraction), Rc::new(to_value))))
    }

    /// How a drag changes the value, `DragMapping::vertical(120.0)` unless set.
    pub fn drag(self, mapping: DragMapping) -> Self {
        self.with(|config| config.mapping = mapping)
    }

    /// Let the pointer reach the control only where `area` says so, for a point
    /// in the control and its size. Elsewhere it reaches what is behind.
    ///
    /// This does not hold for modifiers around the control, such as a frame.
    pub fn hit_area(self, area: impl Fn(Point, Size) -> bool + 'static) -> Self {
        self.with(|config| config.hit_area = Some(Rc::new(area)))
    }

    /// Set this value on a double click or double tap. It replaces
    /// [`reset_with`](Self::reset_with).
    pub fn reset_to(self, value: T) -> Self {
        self.with(|config| config.reset = Some(Reset::To(value)))
    }

    /// Run `action` on a double click or double tap, for example to bring back
    /// more than the number. It replaces [`reset_to`](Self::reset_to).
    pub fn reset_with(self, action: impl Fn() + 'static) -> Self {
        self.with(|config| config.reset = Some(Reset::With(Rc::new(action))))
    }

    /// Choose what a key does, given the present value. `None` leaves the key
    /// to the control.
    ///
    /// When assistive technology increases or decreases the value, this gets
    /// the Up or the Down key.
    pub fn map_key(
        self,
        map: impl Fn(KeyCode, KeyModifiers, T) -> Option<ValueKey<T>> + 'static,
    ) -> Self {
        self.with(|config| config.map_key = Some(Rc::new(map)))
    }

    /// Give new values to `write` instead of the binding, for a model that
    /// decides what becomes of them. The control shows what the binding says.
    pub fn set_with(self, write: impl Fn(T) + 'static) -> Self {
        self.with(|config| config.write = Some(Rc::new(write)))
    }

    /// What to do when a drag is cancelled, instead of writing the old value.
    /// `save` runs when the drag begins, and what it returns runs if the drag
    /// has changed something and is cancelled.
    pub fn restoring<R: FnOnce() + 'static>(self, save: impl Fn() -> R + 'static) -> Self {
        self.with(|config| config.save = Some(Rc::new(move || Box::new(save()))))
    }

    /// Called with each value that was written: what the user chose, or the old
    /// value when a drag is cancelled.
    pub fn on_change(self, action: impl Fn(T) + 'static) -> Self {
        self.with(|config| config.on_change = Some(Rc::new(action)))
    }

    /// Called before and after changes that belong together, for example to
    /// undo them as one: around a drag, and around a change by a key, a tap or
    /// assistive technology. There may be no change in between.
    pub fn on_edit(self, action: impl Fn(EditPhase) + 'static) -> Self {
        self.with(|config| config.on_edit = Some(Rc::new(action)))
    }

    pub fn enabled(self, enabled: bool) -> Self {
        self.with(|config| config.enabled = enabled)
    }

    /// The value as assistive technology reads it, for example "-6 dB". The
    /// number unless set.
    pub fn value_text(self, text: impl Fn(T) -> String + 'static) -> Self {
        self.with(|config| config.text = Some(Rc::new(text)))
    }

    /// How the control looks. This is described again when something in the
    /// state changes.
    ///
    /// It is only there to be looked at. A button or another control in it
    /// would take the press away from this one, and assistive technology would
    /// not find it.
    ///
    /// Without content, the control draws nothing and takes the space it is
    /// offered, so that it can lie over something else.
    pub fn content<V: View + 'static>(
        self,
        content: impl Fn(ValueControlState<T>) -> V + 'static,
    ) -> Self {
        self.with(|config| {
            config.content = Some(Rc::new(move |state| Box::new(content(state))));
        })
    }
}

impl<T: StepValue> Config<T> {
    fn is_enabled(&self) -> bool {
        self.enabled && IsEnabled::current()
    }

    /// Whether there is something to choose.
    fn works(&self) -> bool {
        let width = self.end.to_f64() - self.start.to_f64();
        self.start < self.end && (width.is_finite() || self.scale.is_some())
    }

    /// The value as far as the range allows it.
    fn clamped(&self, value: T) -> T {
        if value > self.end {
            self.end
        } else if value >= self.start {
            value
        } else {
            // Also what is not a number.
            self.start
        }
    }

    fn shown(&self) -> T {
        self.clamped(self.value.get())
    }

    fn fraction_of(&self, value: T) -> f64 {
        if !self.works() {
            return 0.0;
        }
        let value = self.clamped(value);
        let fraction = match &self.scale {
            Some((to_fraction, _)) => to_fraction(value),
            None => {
                let start = self.start.to_f64();
                (value.to_f64() - start) / (self.end.to_f64() - start)
            }
        };
        if fraction.is_nan() {
            0.0
        } else {
            fraction.clamp(0.0, 1.0)
        }
    }

    fn value_at(&self, fraction: f64) -> Option<T> {
        let value = match &self.scale {
            Some((_, to_value)) => to_value(fraction),
            None if fraction <= 0.0 => self.start,
            None if fraction >= 1.0 => self.end,
            None => {
                let start = self.start.to_f64();
                T::from_f64(start + fraction * (self.end.to_f64() - start))
            }
        };
        self.allowed(value)
    }

    /// The nearest value that can be chosen, unless this is not a number.
    fn allowed(&self, value: T) -> Option<T> {
        if value.to_f64().is_nan() || !self.works() {
            return None;
        }
        let value = self.clamped(value);
        let (start, end) = (self.start.to_f64(), self.end.to_f64());
        let snap = self.snap.map_or(0.0, StepValue::to_f64);
        if !(snap > 0.0 && snap.is_finite() && start.is_finite()) {
            return Some(value);
        }
        let mut steps = libm::round((value.to_f64() - start) / snap);
        // The end is a step also if rounding has moved it a little.
        let slack = snap * 1e-3;
        if start + steps * snap > end + slack {
            steps -= 1.0;
        }
        let snapped = start + steps * snap;
        if libm::fabs(snapped - end) <= slack {
            return Some(self.end);
        }
        Some(self.clamped(T::from_f64(snapped)))
    }

    /// The value after a number of steps.
    fn stepped(&self, count: u32, up: bool, fine: bool) -> Option<T> {
        let is_whole = T::from_f64(0.25).to_f64() == 0.0;
        let value = self.shown();
        let step = match (fine, self.fine_step, self.step) {
            (true, Some(step), _) | (false, _, Some(step)) => Some(step),
            _ if is_whole => Some(T::ONE),
            (true, _, Some(step)) => Some(T::from_f64(step.to_f64() / 10.0)),
            _ if self.scale.is_some() => None,
            _ => {
                let part = if fine { 1e-3 } else { 1e-2 };
                let width = self.end.to_f64() - self.start.to_f64();
                Some(T::from_f64(width * part))
            }
        };
        // Nothing is a step away from an end without end, such as silence.
        let Some(step) = step.filter(|_| value.to_f64().is_finite()) else {
            let part = f64::from(count) * if fine { 1e-3 } else { 1e-2 };
            let way = if up { part } else { -part };
            let next = self.value_at((self.fraction_of(value) + way).clamp(0.0, 1.0))?;
            return match self.snap {
                // It has snapped back.
                Some(snap) if next == value || (next > value) != up => {
                    self.allowed(value.offset(snap, up))
                }
                _ => Some(next),
            };
        };
        let step = match self.snap {
            Some(snap) if snap > step => snap,
            _ => step,
        };
        let next = (0..count).fold(value, |value, _| value.offset(step, up));
        self.allowed(next)
    }

    /// Write a value as the user chose it.
    fn write(&self, value: T) {
        match &self.write {
            Some(write) => write(value),
            None => self.value.set(value),
        }
        if let Some(on_change) = &self.on_change {
            on_change(value);
        }
    }

    fn edit(&self, phase: EditPhase) {
        if let Some(on_edit) = &self.on_edit {
            on_edit(phase);
        }
    }

    /// Choose a value at once.
    fn choose(&self, value: Option<T>) {
        if let Some(value) = value
            && !is_same(value, self.value.get())
        {
            self.edit(EditPhase::Started);
            self.write(value);
            self.edit(EditPhase::Ended);
        }
    }

    /// Do what a double click does, at once.
    fn reset(&self) {
        match &self.reset {
            Some(Reset::To(value)) => self.choose(self.allowed(*value)),
            Some(Reset::With(action)) => {
                self.edit(EditPhase::Started);
                action();
                self.edit(EditPhase::Ended);
            }
            None => {}
        }
    }

    /// Whether the key belongs to the control.
    fn key(&self, key: KeyCode, modifiers: KeyModifiers) -> bool {
        if !self.works() {
            return false;
        }
        if let Some(map) = &self.map_key
            && let Some(action) = map(key, modifiers, self.shown())
        {
            match action {
                ValueKey::Set(value) => self.choose(self.allowed(value)),
                ValueKey::Reset => self.reset(),
                ValueKey::Ignore => {}
            }
            return true;
        }
        if modifiers.control || modifiers.alt || modifiers.super_key {
            return false;
        }
        self.choose(match key {
            KeyCode::Up | KeyCode::Right => self.stepped(1, true, modifiers.shift),
            KeyCode::Down | KeyCode::Left => self.stepped(1, false, modifiers.shift),
            KeyCode::PageUp => self.stepped(10, true, false),
            KeyCode::PageDown => self.stepped(10, false, false),
            KeyCode::Home => self.allowed(self.start),
            KeyCode::End => self.allowed(self.end),
            _ => return false,
        });
        true
    }
}

fn is_same<T: StepValue>(a: T, b: T) -> bool {
    a == b || (a.to_f64().is_nan() && b.to_f64().is_nan())
}

/// A drag that goes on.
struct Dragging<T> {
    before: T,
    /// The last value that was written. A model can have made another of it.
    sent: T,
    /// Whether there is something to bring back.
    changed: bool,
    restore: Option<Restore>,
    /// The fraction that the movement counts from, and where that was.
    base: f64,
    base_at: f32,
    fine: bool,
    /// The press was a double click, which has done all there is to do.
    inert: bool,
}

struct ValueBehaviour<T: StepValue> {
    config: Rc<Config<T>>,
    specs: [GestureSpec; 2],
    dragging: Option<Dragging<T>>,
}

impl<T: StepValue> ValueBehaviour<T> {
    fn new(config: &Rc<Config<T>>) -> Self {
        Self {
            config: config.clone(),
            specs: config.mapping.gestures(),
            dragging: None,
        }
    }

    fn follow(&mut self, config: &Rc<Config<T>>) {
        if !Rc::ptr_eq(&self.config, config) {
            if self.config.mapping != config.mapping {
                self.specs = config.mapping.gestures();
            }
            self.config = config.clone();
        }
    }

    fn start(&mut self, drag: &DragEvent) {
        let config = self.config.clone();
        let before = config.value.get();
        let resets = drag.click_count >= 2 && config.reset.is_some();
        self.dragging = Some(Dragging {
            before,
            sent: before,
            changed: false,
            restore: config.save.as_ref().map(|save| save()),
            base: config.fraction_of(before),
            base_at: config.mapping.along(drag.location),
            fine: drag.modifiers.shift,
            inert: resets,
        });
        config.edit(EditPhase::Started);
        match &config.reset {
            Some(Reset::To(value)) if resets => self.send(config.allowed(*value)),
            Some(Reset::With(action)) if resets => {
                // What it does cannot be seen from here.
                if let Some(dragging) = &mut self.dragging {
                    dragging.changed = true;
                }
                action();
            }
            _ if config.mapping.is_track() => self.go_to(drag),
            _ => {}
        }
    }

    /// Follow the pointer.
    fn go_to(&mut self, drag: &DragEvent) {
        let config = self.config.clone();
        let Some(dragging) = self.dragging.as_mut().filter(|dragging| !dragging.inert) else {
            return;
        };
        let mapping = &config.mapping;
        let fraction = if let Mapping::Travel(travel) = mapping.kind {
            let (at, travel) = (mapping.along(drag.location), f64::from(travel));
            let factor = if dragging.fine { mapping.fine } else { 1.0 };
            let way = (f64::from(at) - f64::from(dragging.base_at)) / travel * factor;
            if travel <= 0.0 || way.is_nan() {
                return;
            }
            let fraction = (dragging.base + way).clamp(0.0, 1.0);
            if drag.modifiers.shift != dragging.fine {
                (dragging.base, dragging.base_at) = (fraction, at);
                dragging.fine = drag.modifiers.shift;
            }
            Some(fraction)
        } else {
            mapping.on_track(drag.location, drag.size)
        };
        let Some(fraction) = fraction else {
            return;
        };
        let before = dragging.before;
        // What is where the drag began is exactly the value from there. If the
        // range does not allow that one, the drag does not go back to it.
        let returns = !dragging.changed || config.clamped(before) == before;
        let value = if returns && fraction == config.fraction_of(before) {
            Some(before)
        } else {
            config.value_at(fraction)
        };
        self.send(value);
    }

    fn send(&mut self, value: Option<T>) {
        if let (Some(dragging), Some(value)) = (&mut self.dragging, value)
            && !is_same(value, dragging.sent)
        {
            dragging.sent = value;
            dragging.changed = true;
            self.config.write(value);
        }
    }

    /// What is left to do for a drag that is cancelled.
    fn cancel(&mut self) -> Option<impl FnOnce() + use<T>> {
        let dragging = self.dragging.take()?;
        let config = self.config.clone();
        Some(move || {
            if dragging.changed {
                match dragging.restore {
                    Some(restore) => restore(),
                    None => config.write(dragging.before),
                }
            }
            config.edit(EditPhase::Cancelled);
        })
    }

    fn drag(&mut self, drag: &DragEvent) -> bool {
        match drag.phase {
            GesturePhase::Started => {
                if !self.config.works() {
                    return false;
                }
                self.start(drag);
            }
            // It was cancelled while it went on.
            _ if self.dragging.is_none() => return false,
            GesturePhase::Moved => self.go_to(drag),
            GesturePhase::Ended => {
                self.dragging = None;
                self.config.edit(EditPhase::Ended);
            }
            GesturePhase::Cancelled => {
                if let Some(cancel) = self.cancel() {
                    cancel();
                }
            }
        }
        true
    }

    fn tap(&mut self, tap: &TapEvent) {
        let config = &self.config;
        // With a mouse, the press has done this already.
        if tap.pointer == PointerKind::Mouse || !config.works() {
            return;
        }
        if tap.count % 2 == 0 && config.reset.is_some() {
            config.reset();
        } else if let Some(fraction) = config.mapping.on_track(tap.location, tap.size) {
            config.choose(config.value_at(fraction));
        }
    }
}

impl<T: StepValue> Behaviour for ValueBehaviour<T> {
    fn gestures(&self) -> &[GestureSpec] {
        &self.specs
    }

    fn gesture(&mut self, gesture: &GestureInput) -> bool {
        match gesture {
            GestureInput::Drag(event) => self.drag(event),
            GestureInput::Tap(event) => {
                self.tap(event);
                true
            }
            _ => false,
        }
    }

    fn key(&mut self, event: &KeyEvent) -> bool {
        let KeyEvent::Pressed { keycode, modifiers } = event else {
            return false;
        };
        // The drag decides until it ends.
        self.dragging.is_some() || self.config.key(*keycode, *modifiers)
    }

    fn accessibility(&self) -> AccessibilityProperties {
        let config = &self.config;
        let value = config.shown();
        let mut properties = AccessibilityProperties::new(AccessibilityRole::Slider)
            .actions(AccessibilityActions::ADJUST.union(AccessibilityActions::SET_VALUE));
        if let Some(text) = &config.text {
            properties = properties.value(text(value));
        }
        let next = config.stepped(1, true, false).unwrap_or(value);
        let last = config.stepped(1, false, false).unwrap_or(value);
        let step = (next.to_f32() - value.to_f32()).max(value.to_f32() - last.to_f32());
        properties.range = Some(AccessibilityRange {
            value: value.to_f32(),
            min: config.start.to_f32(),
            max: config.end.to_f32(),
            // None is told next to an end without end.
            step: if step.is_finite() { step } else { 0.0 },
        });
        properties
    }

    fn act(&mut self, action: &AccessibilityAction) -> bool {
        if self.dragging.is_some() || !self.config.works() {
            return false;
        }
        let key = match action {
            AccessibilityAction::Increment => KeyCode::Up,
            AccessibilityAction::Decrement => KeyCode::Down,
            AccessibilityAction::SetValue(value) if value.is_finite() => {
                // 0.3 is 0.3 also with more digits.
                let value = alloc::format!("{value}")
                    .parse()
                    .unwrap_or(f64::from(*value));
                let value = T::from_f64(value);
                self.config.choose(self.config.allowed(value));
                return true;
            }
            _ => return false,
        };
        self.config.key(key, KeyModifiers::empty())
    }

    fn interrupted(&mut self) {
        if let Some(cancel) = self.cancel() {
            after_update(Box::new(cancel));
        }
    }

    fn contains(&self, point: Point, size: Size) -> bool {
        (self.config.hit_area.as_ref()).is_none_or(|area| area(point, size))
    }
}

fn describe<T: StepValue>(
    view: &ValueControl<T>,
    object: &HostRenderObject<ValueBehaviour<T>>,
) -> Box<dyn View> {
    let Some(content) = &view.config.content else {
        return Box::new(Drawing::of((), |_, _, _| {}));
    };
    let value = view.config.shown();
    let host = object.state();
    content(ValueControlState {
        value,
        fraction: view.config.fraction_of(value),
        dragging: object.behaviour.dragging.is_some(),
        hovered: host.hovered,
        focused: host.focused,
        focus_ring: host.focus_ring,
        enabled: host.enabled,
    })
}

impl<T: StepValue> View for ValueControl<T> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_child_views(
            self.clone(),
            |view| {
                HostRenderObject::new(ValueBehaviour::new(&view.config), view.config.is_enabled())
            },
            Some(follow),
            ChildViews::Interactive(describe),
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.config.value]
    }

    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        (previous.as_any().downcast_ref::<Self>())
            .is_some_and(|previous| Rc::ptr_eq(&self.config, &previous.config))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn follow<T: StepValue>(
    object: &mut HostRenderObject<ValueBehaviour<T>>,
    view: &ValueControl<T>,
) -> UpdateResult {
    object.behaviour.follow(&view.config);
    if object.set_enabled(view.config.is_enabled()) {
        UpdateResult::Updated
    } else {
        UpdateResult::NoChange
    }
}
