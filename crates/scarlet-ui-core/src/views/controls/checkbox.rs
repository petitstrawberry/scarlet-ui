use super::{Control, ControlView, Interaction, draw_label, fitting, label_width, scaled};
use crate::accessibility::{
    AccessibilityActions, AccessibilityInfo, AccessibilityProperties, AccessibilityRole,
};
use crate::animation::{Animatable, Animated, Animation};
use crate::color::{Color, ColorPalette};
use crate::element::{Element, LayoutConstraints};
use crate::geometry::{Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::state::{Binding, Listenable, State};
use crate::view::View;
use crate::views::{motion, style};
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;
use core::time::Duration;

const BOX: f32 = 16.0;
const RADIUS: f32 = 4.5;
const CLEAR: Animation = Animation::ease_out(Duration::from_millis(140));

/// A box to check, with a label that belongs to it.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let agreed = State::new(StateId::new(1), false);
/// let view = Checkbox::new("I agree", agreed);
/// ```
///
/// Use a [`Toggle`](crate::views::Toggle) for a setting that takes effect at
/// once, and a check box for one of several choices in a form or a list.
#[derive(Clone)]
pub struct Checkbox {
    label: String,
    is_on: State<bool>,
    mixed: bool,
    enabled: bool,
    on_change: Option<Rc<dyn Fn(bool)>>,
}

impl Checkbox {
    pub fn new(label: impl Into<String>, is_on: impl Into<Binding<bool>>) -> Self {
        Self {
            label: label.into(),
            is_on: is_on.into().into_state(),
            mixed: false,
            enabled: true,
            on_change: None,
        }
    }

    /// Show that only some of what this box stands for is on. A click then
    /// turns all of it on.
    pub fn mixed(mut self, mixed: bool) -> Self {
        self.mixed = mixed;
        self
    }

    /// Called with the new value when the user changes it.
    pub fn on_change(mut self, callback: impl Fn(bool) + 'static) -> Self {
        self.on_change = Some(Rc::new(callback));
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

impl View for Checkbox {
    fn create_element(&self) -> Box<dyn Element> {
        self.control_element()
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.is_on]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl ControlView for Checkbox {
    type Control = CheckboxControl;

    fn control(&self) -> CheckboxControl {
        CheckboxControl {
            is_on: self.is_on.get(),
            mark: Animated::new(if self.is_marked() { 1.0 } else { 0.0 }),
            shows_mixed: self.mixed,
            view: self.clone(),
            width: 0.0,
        }
    }

    fn enabled(&self) -> bool {
        self.enabled
    }
}

impl Checkbox {
    /// Whether there is anything in the box.
    fn is_marked(&self) -> bool {
        self.mixed || self.is_on.get()
    }
}

pub(crate) struct CheckboxControl {
    is_on: bool,
    /// How much of the mark is there, from 0 to 1.
    mark: Animated<f32>,
    /// The mark is the one for mixed, also while it goes away.
    shows_mixed: bool,
    view: Checkbox,
    width: f32,
}

impl Control for CheckboxControl {
    fn measure(&mut self, constraints: LayoutConstraints) -> Size {
        let label = label_width(&self.view.label);
        let gap = if label > 0.0 { style::CONTROL_GAP } else { 0.0 };
        self.width = (BOX + gap + label).min(constraints.max_width).max(BOX);
        Size::new(self.width, style::control_height())
    }

    fn paint(&self, ctx: &mut PaintContext, bounds: Rect, state: &Interaction) {
        let palette = ColorPalette::current();
        let top = bounds.top() + (bounds.size.height - BOX) / 2.0;
        let square = Rect::from_xywh(bounds.left(), top, BOX, BOX);
        let scale = 1.0 - 0.1 * state.give;
        let amount = self.mark.value();
        if amount != 1.0 {
            let square = scaled(square, scale);
            ctx.fill_rounded_rect(square, RADIUS, state.face(&palette, bounds));
            let edge = palette.text_primary().with_opacity(0.28);
            ctx.stroke_rounded_rect(square, RADIUS, 1.0, edge);
        }
        if amount > 0.0 {
            // It comes from the center, and the line in it is drawn last.
            let mark = scaled(square, scale * (0.5 + 0.5 * amount));
            let accent = state.accent(&palette);
            let accent = accent.with_opacity(accent.a * (2.0 * amount).min(1.0));
            ctx.fill_rounded_rect(mark, RADIUS, accent);
            let unit = mark.size.width / BOX;
            let at = |x: f32, y: f32| Point::new(mark.left() + x * unit, mark.top() + y * unit);
            let points: &[Point] = if self.shows_mixed {
                &[at(4.5, 8.0), at(11.5, 8.0)]
            } else {
                &[at(4.2, 8.3), at(6.9, 11.0), at(11.9, 5.2)]
            };
            let color = Color::WHITE.with_opacity(if state.enabled { 1.0 } else { 0.8 });
            let line = begin_of_line(points, (1.5 * amount - 0.5).min(1.0));
            if line.len() > 1 {
                ctx.stroke_line(line, 1.8, color);
            }
        }
        let x = bounds.left() + BOX + style::CONTROL_GAP;
        let label = fitting(&self.view.label, bounds.right() - x);
        let color = state.text_color(&palette);
        draw_label(ctx, x, bounds.top(), bounds.size.height, &label, color);
        if state.focus_ring {
            let ring = Rect::from_xywh(
                square.left() - 3.0,
                square.top() - 3.0,
                BOX + 6.0,
                BOX + 6.0,
            );
            style::keyboard_focus(ctx, ring, RADIUS + 3.0, None);
        }
    }

    fn activate(&mut self, _at: Option<Point>) {
        let is_on = self.view.mixed || !self.view.is_on.get();
        self.view.is_on.set(is_on);
        if let Some(callback) = &self.view.on_change {
            callback(is_on);
        }
    }

    fn gives_way(&self) -> bool {
        true
    }

    fn is_moving(&self) -> bool {
        self.mark.is_active()
    }

    fn advance(&mut self, elapsed: Option<Duration>) -> bool {
        motion::advance(&mut self.mark, elapsed)
    }

    fn accessibility(&self) -> AccessibilityInfo {
        let mut properties = AccessibilityProperties::new(AccessibilityRole::CheckBox)
            .label(self.view.label.as_str())
            .actions(AccessibilityActions::ACTIVATE);
        // A check box that says neither is mixed.
        properties.toggled = (!self.view.mixed).then_some(self.is_on);
        properties.into()
    }

    fn replace(&mut self, new: Self) -> bool {
        let changed = self.is_on != new.is_on
            || self.view.mixed != new.view.mixed
            || self.view.label != new.view.label;
        let is_marked = new.is_on || new.view.mixed;
        if is_marked {
            self.shows_mixed = new.view.mixed;
            let mark = Animation::spring(Duration::from_millis(220), 0.75);
            motion::move_to(&mut self.mark, 1.0, Some(mark));
        } else {
            motion::move_to(&mut self.mark, 0.0, Some(CLEAR));
        }
        self.is_on = new.is_on;
        self.view = new.view;
        changed
    }
}

/// The first part of a line, up to a `share` of its length.
fn begin_of_line(points: &[Point], share: f32) -> Vec<Point> {
    if share >= 1.0 {
        return points.to_vec();
    }
    let length = |a: Point, b: Point| libm::hypotf(b.x - a.x, b.y - a.y);
    let whole: f32 = points.windows(2).map(|pair| length(pair[0], pair[1])).sum();
    let mut left = whole * share;
    let mut line = points[..1].to_vec();
    for pair in points.windows(2) {
        if left <= 0.0 {
            break;
        }
        let part = (left / length(pair[0], pair[1])).min(1.0);
        line.push(pair[0].interpolate(&pair[1], part));
        left -= length(pair[0], pair[1]);
    }
    line
}
