use super::{Control, ControlView, Interaction, MAX_HANDS};
use crate::accessibility::{
    AccessibilityAction, AccessibilityActions, AccessibilityInfo, AccessibilityPart,
    AccessibilityProperties, AccessibilityRange, AccessibilityRole,
};
use crate::animation::{Animated, Animation};
use crate::element::{Element, LayoutConstraints};
use crate::event::{GesturePhase, KeyCode, TouchDragAxis};
use crate::geometry::{EdgeInsets, Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::state::{Binding, Listenable, State};
use crate::view::View;
use crate::views::slider::{paint_thumb, paint_track, thumb_width};
use crate::views::{motion, style};
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;
use core::ops::RangeInclusive;
use core::time::Duration;

/// Choose a smallest and a largest value on one track.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let from = State::new(StateId::new(1), 20.0);
/// let to = State::new(StateId::new(2), 80.0);
/// let view = RangeSlider::new(from, to)
///     .range(0.0..=200.0)
///     .step(5.0)
///     .labels("Lowest price", "Highest price");
/// ```
///
/// Tab goes from one thumb to the other. The arrow keys, Page Up, Page Down,
/// Home and End move it as in a [`Slider`](crate::views::Slider).
/// With two fingers, each moves a thumb.
#[derive(Clone)]
pub struct RangeSlider {
    ends: [State<f32>; 2],
    min: f32,
    max: f32,
    step: f32,
    distance: f32,
    labels: [String; 2],
    enabled: bool,
    on_change: Option<Rc<dyn Fn(f32, f32)>>,
}

impl RangeSlider {
    pub fn new(lower: impl Into<Binding<f32>>, upper: impl Into<Binding<f32>>) -> Self {
        Self {
            ends: [lower.into().into_state(), upper.into().into_state()],
            min: 0.0,
            max: 1.0,
            step: 0.0,
            distance: 0.0,
            labels: ["Minimum", "Maximum"].map(String::from),
            enabled: true,
            on_change: None,
        }
    }

    /// The values at both ends of the track, 0 and 1 unless set.
    pub fn range(mut self, range: RangeInclusive<f32>) -> Self {
        (self.min, self.max) = (*range.start(), *range.end());
        self
    }

    /// Keep to multiples of this, counted from the start of the range.
    pub fn step(mut self, step: f32) -> Self {
        self.step = step.max(0.0);
        self
    }

    /// How far the two values stay apart, 0 unless set.
    pub fn minimum_distance(mut self, distance: f32) -> Self {
        self.distance = distance.max(0.0);
        self
    }

    /// What assistive technology calls the two values.
    pub fn labels(mut self, lower: impl Into<String>, upper: impl Into<String>) -> Self {
        self.labels = [lower.into(), upper.into()];
        self
    }

    /// Called with both values when the user changes one of them.
    pub fn on_change(mut self, callback: impl Fn(f32, f32) + 'static) -> Self {
        self.on_change = Some(Rc::new(callback));
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    fn values(&self) -> [f32; 2] {
        [self.ends[0].get(), self.ends[1].get()]
    }

    /// Set one end as near to a value as the other end allows.
    fn set(&self, end: usize, value: f32) {
        if !value.is_finite() {
            return;
        }
        let snap = |value: f32, round: fn(f32) -> f32| {
            if self.step > 0.0 {
                self.min + round((value - self.min) / self.step) * self.step
            } else {
                value
            }
        };
        let other = self.ends[1 - end].get();
        // The distance can end between two steps. A little less than a step is
        // one that was rounded.
        let (first, last) = if end == 0 {
            let last = snap(other - self.distance, |steps| libm::floorf(steps + 0.001));
            (self.min, last)
        } else {
            let first = snap(other + self.distance, |steps| libm::ceilf(steps - 0.001));
            (first, self.max)
        };
        let value = snap(value, libm::roundf)
            .min(last)
            .max(first)
            .max(self.min)
            .min(self.max);
        if value.is_finite() && self.ends[end].get() != value {
            self.ends[end].set(value);
            if let Some(callback) = &self.on_change {
                let [lower, upper] = self.values();
                callback(lower, upper);
            }
        }
    }

    fn keyboard_step(&self) -> f32 {
        self.step.max((self.max - self.min) / 100.0)
    }

    /// Where a value is on the track, from 0 to 1.
    fn part(&self, value: f32) -> f32 {
        let part = (value - self.min) / (self.max - self.min);
        if part.is_finite() {
            part.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

impl View for RangeSlider {
    fn create_element(&self) -> Box<dyn Element> {
        self.control_element()
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.ends[0], &self.ends[1]]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl ControlView for RangeSlider {
    type Control = RangeSliderControl;

    fn control(&self) -> RangeSliderControl {
        let values = self.values();
        RangeSliderControl {
            shown: values.map(|value| Animated::new(self.part(value))),
            values,
            view: self.clone(),
            size: Size::ZERO,
            active: 0,
            pressed: false,
            held: [None; MAX_HANDS],
        }
    }

    fn enabled(&self) -> bool {
        self.enabled
    }
}

pub(crate) struct RangeSliderControl {
    view: RangeSlider,
    values: [f32; 2],
    /// Where the thumbs are on the track, from 0 to 1.
    shown: [Animated<f32>; 2],
    size: Size,
    /// The thumb that takes the keys, and was dragged last.
    active: usize,
    /// Whether a finger is on it that has not moved it yet.
    pressed: bool,
    /// The thumb that each pointer drags.
    held: [Option<usize>; MAX_HANDS],
}

impl RangeSliderControl {
    /// The start and the width of the track.
    fn track(&self) -> (f32, f32) {
        let thumb = thumb_width();
        (thumb / 2.0, (self.size.width - thumb).max(1.0))
    }

    fn thumb_x(&self, end: usize) -> f32 {
        let (start, width) = self.track();
        start + self.shown[end].value() * width
    }

    fn is_held(&self, end: usize) -> bool {
        self.held.contains(&Some(end))
    }

    /// The thumb that a press belongs to.
    fn thumb_for(&self, x: f32) -> usize {
        let end = self.nearest(x);
        // Two fingers have a thumb each.
        if self.is_held(end) { 1 - end } else { end }
    }

    fn nearest(&self, x: f32) -> usize {
        let [lower, upper] = [self.thumb_x(0), self.thumb_x(1)];
        if (upper - lower).abs() < 1.0 {
            // One above the other. At an end of the track, only one of them can
            // go anywhere.
            return match self.shown[1].value() {
                at if at >= 1.0 => 0,
                at if at <= 0.0 => 1,
                _ => usize::from(x >= lower),
            };
        }
        usize::from((x - upper).abs() < (x - lower).abs())
    }

    fn follow(&mut self, end: usize, x: f32) {
        let (start, width) = self.track();
        let part = ((x - start) / width).clamp(0.0, 1.0);
        let view = &self.view;
        view.set(end, view.min + (view.max - view.min) * part);
        self.show(self.view.values());
    }

    fn show(&mut self, values: [f32; 2]) {
        let (_, width) = self.track();
        for (end, value) in values.into_iter().enumerate() {
            let part = self.view.part(value);
            let distance = (part - self.shown[end].value()) * width;
            // Under the pointer at once, and less than a pixel is not worth
            // any frames.
            let glide = !self.is_held(end) && distance.abs() >= 1.0;
            let glide = glide.then(|| Animation::ease_out(Duration::from_millis(180)));
            if *self.shown[end].target() != part {
                motion::move_to(&mut self.shown[end], part, glide);
            }
        }
        self.values = values;
    }

    fn set(&mut self, end: usize, value: f32) {
        self.active = end;
        self.view.set(end, value);
    }

    fn thumb_rect(&self, end: usize) -> Rect {
        let width = style::touch_target(thumb_width());
        Rect::from_xywh(
            self.thumb_x(end) - width / 2.0,
            0.0,
            width,
            self.size.height,
        )
    }
}

impl Control for RangeSliderControl {
    fn measure(&mut self, constraints: LayoutConstraints) -> Size {
        let width = if constraints.max_width.is_finite() {
            constraints.max_width
        } else {
            constraints.min_width.max(200.0)
        };
        let height = style::touch_target(style::metrics().slider_height);
        self.size = Size::new(width, height);
        self.size
    }

    fn paint(&self, ctx: &mut PaintContext, bounds: Rect, state: &Interaction) {
        let (start, width) = self.track();
        let y = bounds.center().y;
        let [from, to] = [0, 1].map(|end| self.shown[end].value() * width);
        let track = (bounds.left() + start, width);
        let dragging = self.pressed || self.held != [None; MAX_HANDS];
        paint_track(ctx, track, from..to, y, state.enabled, dragging);
        // The one in use is on top.
        for end in [1 - self.active, self.active] {
            let center = Point::new(bounds.left() + self.thumb_x(end), y);
            let is_active = end == self.active;
            let is_held = self.is_held(end) || is_active && self.pressed;
            let held = if is_active || is_held {
                state.give
            } else {
                0.0
            };
            paint_thumb(ctx, center, thumb_width(), held, is_held);
            if is_active && state.focus_ring {
                let radius = thumb_width() / 2.0 + 3.0;
                let ring = Rect::from_xywh(center.x - radius, y - 11.0, radius * 2.0, 22.0);
                style::keyboard_focus(ctx, ring, 11.0, None);
            }
        }
    }

    fn outsets(&self) -> EdgeInsets {
        // A thumb grows while it is held.
        EdgeInsets::all(10.0)
    }

    fn reads_backdrop(&self) -> bool {
        true
    }

    fn gives_way(&self) -> bool {
        true
    }

    fn drag_axis(&self, _: Point) -> Option<TouchDragAxis> {
        Some(TouchDragAxis::Horizontal)
    }

    fn hands(&self) -> usize {
        MAX_HANDS
    }

    fn press(&mut self, at: Point) {
        self.active = self.thumb_for(at.x);
        self.pressed = true;
    }

    fn release(&mut self, _: bool) {
        self.pressed = false;
        // The other one may still be in use.
        if self.is_held(1 - self.active) && !self.is_held(self.active) {
            self.active = 1 - self.active;
        }
    }

    fn drag_by(&mut self, hand: usize, at: Point, phase: GesturePhase) {
        if phase == GesturePhase::Started {
            self.active = self.thumb_for(at.x);
            // From afar, the thumb comes to the pointer.
            self.follow(self.active, at.x);
            self.held[hand] = Some(self.active);
            return;
        }
        let Some(end) = self.held[hand] else {
            return;
        };
        if phase != GesturePhase::Cancelled {
            self.follow(end, at.x);
        }
        if phase != GesturePhase::Moved {
            self.held[hand] = None;
            // The other one may still be in use.
            if self.is_held(1 - end) {
                self.active = 1 - end;
            }
        }
    }

    fn activate(&mut self, at: Option<Point>) {
        if let Some(at) = at {
            let end = self.thumb_for(at.x);
            self.follow(end, at.x);
            if !self.is_held(1 - end) {
                self.active = end;
            }
        }
    }

    fn key(&mut self, key: KeyCode) -> bool {
        // Not what is shown, since more keys can come before the next frame.
        let value = self.view.values()[self.active];
        let step = self.view.keyboard_step();
        let value = match key {
            KeyCode::Left | KeyCode::Down => value - step,
            KeyCode::Right | KeyCode::Up => value + step,
            KeyCode::PageDown => value - 10.0 * step,
            KeyCode::PageUp => value + 10.0 * step,
            KeyCode::Home => self.view.min,
            KeyCode::End => self.view.max,
            _ => return false,
        };
        self.view.set(self.active, value);
        true
    }

    fn next_part(&mut self, backwards: bool) -> bool {
        let next = usize::from(!backwards);
        core::mem::replace(&mut self.active, next) != next
    }

    fn accessibility(&self) -> AccessibilityInfo {
        let mut info =
            AccessibilityInfo::from(AccessibilityProperties::new(AccessibilityRole::Group));
        info.parts = [0, 1]
            .map(|end| {
                let actions = AccessibilityActions::ADJUST.union(AccessibilityActions::SET_VALUE);
                let mut properties = AccessibilityProperties::new(AccessibilityRole::Slider)
                    .label(self.view.labels[end].as_str())
                    .actions(actions);
                properties.range = Some(AccessibilityRange {
                    value: self.values[end],
                    min: self.view.min,
                    max: self.view.max,
                    step: self.view.keyboard_step(),
                });
                AccessibilityPart::new(end as u32 + 1, self.thumb_rect(end), properties)
            })
            .into();
        info.focused_part = Some(self.active as u32 + 1);
        info
    }

    fn act(&mut self, part: u32, action: &AccessibilityAction) -> bool {
        let Some(end @ (0 | 1)) = (part as usize).checked_sub(1) else {
            return false;
        };
        let step = self.view.keyboard_step();
        let now = self.view.values()[end];
        let value = match action {
            AccessibilityAction::Increment => now + step,
            AccessibilityAction::Decrement => now - step,
            AccessibilityAction::SetValue(value) => *value,
            _ => return false,
        };
        self.set(end, value);
        true
    }

    fn is_moving(&self) -> bool {
        self.shown.iter().any(Animated::is_active)
    }

    fn advance(&mut self, elapsed: Option<Duration>) -> bool {
        let [lower, upper] = &mut self.shown;
        let moved = motion::advance(lower, elapsed);
        motion::advance(upper, elapsed) || moved
    }

    fn replace(&mut self, new: Self) -> bool {
        let same_range = (self.view.min, self.view.max) == (new.view.min, new.view.max);
        let changed = self.values != new.values || !same_range;
        self.view = new.view;
        if changed {
            self.show(new.values);
        }
        changed
    }
}
