use super::{Control, ControlView, Interaction, draw_label, fitting, label_width};
use crate::accessibility::{
    AccessibilityAction, AccessibilityActions, AccessibilityInfo, AccessibilityProperties,
    AccessibilityRole,
};
use crate::animation::{AnimatedValue, Animation, Transition, with_animation};
use crate::color::{Color, ColorPalette};
use crate::element::{ComponentElement, Element, LayoutConstraints};
use crate::event::KeyCode;
use crate::geometry::{Alignment, EdgeInsets, Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::state::{Binding, Listenable, State};
use crate::view::{View, ViewExt};
use crate::views::{VStack, motion, style};
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;
use core::time::Duration;

pub(crate) const ARROW: f32 = 16.0;
pub(crate) const TURN: Animation = Animation::ease_out(Duration::from_millis(160));

/// A label that shows and hides the content below it.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let shown = State::new(StateId::new(1), false);
/// let quality = State::new(StateId::new(2), 0.8_f32);
/// let view = DisclosureGroup::new("Advanced", shown, Slider::new(quality));
/// ```
///
/// Hidden content is not mounted, so what it keeps to itself, such as a scroll
/// position, starts anew. The right and left arrow keys show and hide it.
#[derive(Clone)]
pub struct DisclosureGroup<V: View + Clone> {
    label: String,
    is_expanded: State<bool>,
    content: V,
}

impl<V: View + Clone> DisclosureGroup<V> {
    pub fn new(
        label: impl Into<String>,
        is_expanded: impl Into<Binding<bool>>,
        content: V,
    ) -> Self {
        Self {
            label: label.into(),
            is_expanded: is_expanded.into().into_state(),
            content,
        }
    }
}

impl<V: View + Clone> View for DisclosureGroup<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |group| {
            let header = Header {
                label: group.label.clone(),
                is_expanded: group.is_expanded.clone(),
            };
            let content = group.is_expanded.get().then(|| {
                let indent = EdgeInsets::new(ARROW + 4.0, 0.0, 0.0, 0.0);
                (group.content.clone().padding_insets(indent)).transition(Transition::opacity())
            });
            Box::new(
                VStack::new((header, content))
                    .spacing(6.0)
                    .alignment(Alignment::Leading),
            )
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.is_expanded]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Clone)]
struct Header {
    label: String,
    is_expanded: State<bool>,
}

impl View for Header {
    fn create_element(&self) -> Box<dyn Element> {
        self.control_element()
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.is_expanded]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl ControlView for Header {
    type Control = HeaderControl;

    fn control(&self) -> HeaderControl {
        let is_expanded = self.is_expanded.get();
        HeaderControl {
            turn: AnimatedValue::new(turn(is_expanded)),
            is_expanded,
            view: self.clone(),
        }
    }
}

/// How far the arrow is turned, in radians.
pub(crate) fn turn(is_expanded: bool) -> f32 {
    if is_expanded {
        core::f32::consts::FRAC_PI_2
    } else {
        0.0
    }
}

/// Draw the arrow in front of something that can be shown and hidden.
pub(crate) fn paint_arrow(ctx: &mut PaintContext, center: Point, turn: f32, color: Color) {
    let (sin, cos) = libm::sincosf(turn);
    let at =
        |x: f32, y: f32| Point::new(center.x + x * cos - y * sin, center.y + x * sin + y * cos);
    let arrow = [at(-1.8, -4.0), at(2.2, 0.0), at(-1.8, 4.0)];
    ctx.stroke_line(arrow.to_vec(), 1.6, color);
}

struct HeaderControl {
    view: Header,
    is_expanded: bool,
    turn: AnimatedValue<f32>,
}

impl HeaderControl {
    fn set(&self, is_expanded: bool) {
        if self.view.is_expanded.get() != is_expanded {
            with_animation(TURN, || self.view.is_expanded.set(is_expanded));
        }
    }
}

impl Control for HeaderControl {
    fn measure(&mut self, constraints: LayoutConstraints) -> Size {
        let width = ARROW + 4.0 + label_width(&self.view.label);
        let width = width.max(constraints.min_width).min(constraints.max_width);
        Size::new(width, style::control_height())
    }

    fn paint(&self, ctx: &mut PaintContext, bounds: Rect, state: &Interaction) {
        let palette = ColorPalette::current();
        if state.pressed.is_some() || state.hovered.is_some() {
            let strength = if state.pressed.is_some() { 0.10 } else { 0.05 };
            let color = palette.text_primary().with_opacity(strength);
            ctx.fill_rounded_rect(bounds, style::metrics().control_radius, color);
        }
        let center = Point::new(
            bounds.left() + ARROW / 2.0,
            bounds.top() + bounds.size.height / 2.0,
        );
        let color = if state.enabled {
            palette.text_secondary()
        } else {
            palette.text_tertiary()
        };
        paint_arrow(ctx, center, self.turn.value(), color);
        let x = bounds.left() + ARROW + 4.0;
        let label = fitting(&self.view.label, bounds.right() - x);
        let color = state.text_color(&palette);
        draw_label(ctx, x, bounds.top(), bounds.size.height, &label, color);
        if state.focus_ring {
            style::keyboard_focus(ctx, bounds, style::metrics().control_radius, None);
        }
    }

    fn activate(&mut self, _at: Option<Point>) {
        self.set(!self.view.is_expanded.get());
    }

    fn key(&mut self, key: KeyCode) -> bool {
        match key {
            KeyCode::Right => self.set(true),
            KeyCode::Left => self.set(false),
            _ => return false,
        }
        true
    }

    fn accessibility(&self) -> AccessibilityInfo {
        let mut properties = AccessibilityProperties::new(AccessibilityRole::Button)
            .label(self.view.label.as_str())
            .actions(AccessibilityActions::ACTIVATE.union(AccessibilityActions::EXPAND));
        properties.expanded = Some(self.is_expanded);
        properties.into()
    }

    fn act(&mut self, _part: u32, action: &AccessibilityAction) -> bool {
        match action {
            AccessibilityAction::Activate => self.activate(None),
            AccessibilityAction::Expand => self.set(true),
            AccessibilityAction::Collapse => self.set(false),
            _ => return false,
        }
        true
    }

    fn is_moving(&self) -> bool {
        self.turn.is_active()
    }

    fn advance(&mut self, elapsed: Option<Duration>) -> bool {
        motion::advance(&mut self.turn, elapsed)
    }

    fn replace(&mut self, new: Self) -> bool {
        let changed = self.is_expanded != new.is_expanded || self.view.label != new.view.label;
        motion::move_to(&mut self.turn, turn(new.is_expanded), Some(TURN));
        self.is_expanded = new.is_expanded;
        self.view = new.view;
        changed
    }
}
