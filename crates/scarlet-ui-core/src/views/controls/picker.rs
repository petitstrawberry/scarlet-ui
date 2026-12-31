use super::{Control, ControlView, Interaction, draw_label, fitting, label_width, scaled};
use crate::accessibility::{
    AccessibilityAction, AccessibilityActions, AccessibilityInfo, AccessibilityPart,
    AccessibilityProperties, AccessibilityRole,
};
use crate::animation::{AnimatedValue, Animation};
use crate::color::{Color, ColorPalette};
use crate::element::{ComponentElement, Element, LayoutConstraints};
use crate::event::KeyCode;
use crate::event::{GesturePhase, TouchDragAxis};
use crate::geometry::{EdgeInsets, Offset, Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::state::{Binding, Listenable, State};
use crate::view::View;
use crate::views::selection_mark::core::{Cells, Look, MarkCore, Shape, shifted, union};
use crate::views::{Select, SelectStyle, motion, style};
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::time::Duration;

/// How a [`Picker`] shows its options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PickerStyle {
    /// The chosen option, and the others in a menu. For many options.
    #[default]
    Menu,
    /// All of them side by side. For two to five short ones.
    Segmented,
    /// One below the other, each with a round button. For a form.
    Radio,
}

/// Choose one of a few values.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// #[derive(Clone, PartialEq)]
/// enum Unit {
///     Metric,
///     Imperial,
/// }
///
/// let unit = State::new(StateId::new(1), Unit::Metric);
/// let view = Picker::new(unit)
///     .option(Unit::Metric, "Metric")
///     .option(Unit::Imperial, "Imperial")
///     .style(PickerStyle::Segmented);
/// ```
///
/// The arrow keys choose while the picker has the focus. For options that are
/// only known by their index, there is [`Select`].
#[derive(Clone)]
pub struct Picker<T: Clone + PartialEq + Send + Sync + 'static> {
    selection: Binding<T>,
    state: State<T>,
    options: Vec<(T, String)>,
    style: PickerStyle,
    label: String,
    enabled: bool,
    on_change: Option<Rc<dyn Fn(T)>>,
}

impl<T: Clone + PartialEq + Send + Sync + 'static> Picker<T> {
    pub fn new(selection: impl Into<Binding<T>>) -> Self {
        let selection = selection.into();
        Self {
            state: selection.clone().into_state(),
            selection,
            options: Vec::new(),
            style: PickerStyle::default(),
            label: String::new(),
            enabled: true,
            on_change: None,
        }
    }

    /// Add an option that sets the selection to `value`.
    pub fn option(mut self, value: T, label: impl Into<String>) -> Self {
        self.options.push((value, label.into()));
        self
    }

    /// Add several options.
    pub fn options<L: Into<String>>(mut self, options: impl IntoIterator<Item = (T, L)>) -> Self {
        let options = options.into_iter();
        self.options
            .extend(options.map(|(value, label)| (value, label.into())));
        self
    }

    pub fn style(mut self, style: PickerStyle) -> Self {
        self.style = style;
        self
    }

    /// What is chosen, for assistive technology. It is not shown.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// Called with the new value when the user chooses another one.
    pub fn on_change(mut self, callback: impl Fn(T) + 'static) -> Self {
        self.on_change = Some(Rc::new(callback));
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    fn menu(&self) -> Select {
        let values: Arc<[T]> = self
            .options
            .iter()
            .map(|(value, _)| value.clone())
            .collect();
        let chosen = Arc::clone(&values);
        let index = self.selection.bind_map(
            move |value| {
                let found = values.iter().position(|option| option == value);
                found.unwrap_or(usize::MAX)
            },
            move |value, index: usize| {
                if let Some(option) = chosen.get(index) {
                    *value = option.clone();
                }
            },
        );
        let labels = self.options.iter().map(|(_, label)| label.clone());
        let mut select = Select::new(labels.collect(), index)
            .style(SelectStyle::Form)
            .enabled(self.enabled);
        if let Some(callback) = self.on_change.clone() {
            let options = self.options.clone();
            select = select.on_change(move |index| {
                if let Some((value, _)) = options.get(index) {
                    callback(value.clone());
                }
            });
        }
        select
    }
}

impl<T: Clone + PartialEq + Send + Sync + 'static> View for Picker<T> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(
            self.clone(),
            |picker| match picker.style {
                PickerStyle::Menu if picker.label.is_empty() => Box::new(picker.menu()),
                PickerStyle::Menu => {
                    use crate::view::ViewExt;
                    Box::new(picker.menu().accessibility_label(picker.label.clone()))
                }
                _ => Box::new(Choices(picker.clone())),
            },
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A picker that shows all options.
#[derive(Clone)]
pub(super) struct Choices<T: Clone + PartialEq + Send + Sync + 'static>(pub(super) Picker<T>);

impl<T: Clone + PartialEq + Send + Sync + 'static> View for Choices<T> {
    fn create_element(&self) -> Box<dyn Element> {
        self.control_element()
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.0.state]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl<T: Clone + PartialEq + Send + Sync + 'static> ControlView for Choices<T> {
    type Control = ChoicesControl<T>;

    fn control(&self) -> ChoicesControl<T> {
        let chosen = self.0.chosen();
        ChoicesControl {
            picker: self.0.clone(),
            chosen,
            mark: MarkCore::default(),
            dot: AnimatedValue::new(1.0),
            left: None,
            cell: Size::ZERO,
        }
    }

    fn enabled(&self) -> bool {
        self.0.enabled
    }
}

impl<T: Clone + PartialEq + Send + Sync + 'static> Picker<T> {
    fn chosen(&self) -> Option<usize> {
        let value = self.selection.get();
        self.options.iter().position(|(option, _)| *option == value)
    }

    fn choose(&self, index: usize) {
        let Some((value, _)) = self.options.get(index) else {
            return;
        };
        if self.selection.get() != *value {
            self.selection.set(value.clone());
            if let Some(callback) = &self.on_change {
                callback(value.clone());
            }
        }
    }
}

pub(super) struct ChoicesControl<T: Clone + PartialEq + Send + Sync + 'static> {
    picker: Picker<T>,
    chosen: Option<usize>,
    /// The pill of a segmented picker, which can be picked up.
    mark: MarkCore,
    /// How much of the chosen radio button is filled, from 0 to 1.
    dot: AnimatedValue<f32>,
    /// The radio button that was chosen before, which empties meanwhile.
    left: Option<usize>,
    /// The size of one segment or row.
    cell: Size,
}

const SEGMENT_PADDING: f32 = 12.0;
const TRACK_HEIGHT: f32 = 24.0;
const TRACK_RADIUS: f32 = 7.0;
const ROW_HEIGHT: f32 = 24.0;
const CIRCLE: f32 = 16.0;
/// Between the pill and the edge of the track.
const PILL_GAP: f32 = 2.0;
/// How much the pill grows when it is held. It stays in the cell, and the bent
/// rim of the lens stays off the letters.
const PILL_GROWTH: f32 = 6.0;
const PILL_STRENGTH: f32 = 0.5;
/// For what does not depend on where the picker is.
const NOWHERE: Rect = Rect::from_xywh(0.0, 0.0, 0.0, 0.0);

/// How the pill of a segmented picker looks.
fn look() -> Look {
    let palette = ColorPalette::current();
    Look {
        fill: match palette.scheme() {
            crate::color::ColorScheme::Dark => palette.text_primary().with_opacity(0.26),
            _ => palette.surface(),
        },
        // A white drop would hardly be seen.
        gel: palette.primary(),
        radius: TRACK_RADIUS - PILL_GAP,
        inset: Size::new(PILL_GAP, PILL_GAP),
        growth: Size::new(PILL_GROWTH, PILL_GROWTH),
        strength: PILL_STRENGTH,
    }
}

impl<T: Clone + PartialEq + Send + Sync + 'static> ChoicesControl<T> {
    fn is_radio(&self) -> bool {
        self.picker.style == PickerStyle::Radio
    }

    /// The segments, each as high as the track.
    fn segments(&self, bounds: Rect) -> Cells {
        let top = bounds.top() + (self.cell.height - TRACK_HEIGHT) / 2.0;
        Cells {
            first: Rect::from_xywh(bounds.left(), top, self.cell.width, TRACK_HEIGHT),
            count: self.picker.options.len(),
        }
    }

    /// Begin a motion that was just caused.
    fn begin(&mut self) {
        let segments = self.segments(NOWHERE);
        self.mark.begin(&segments, self.picker.chosen());
    }

    /// The pill now. However fast it is, it does not leave the track by more
    /// than its rim.
    fn shape(&self, segments: &Cells, look: &Look) -> Option<Shape> {
        let mut shape = self.mark.shape(segments, self.chosen, look)?;
        let (rim, track) = (PILL_GROWTH / 2.0 - PILL_GAP, segments.first);
        let start = track.left() - rim;
        let end = track.left() + track.size.width * segments.count as f32 + rim;
        let (left, right) = (shape.rect.left(), shape.rect.right());
        if left < start || right > end {
            shape.rect.origin.x = left.max(start);
            shape.rect.size.width = (right.min(end) - left.max(start)).max(0.0);
        }
        Some(shape)
    }

    /// All that the pill covers now and covered before, unless it is at rest.
    fn changed_by_mark(&self) -> Option<Rect> {
        let look = look();
        let segments = self.segments(NOWHERE);
        let shape = self.shape(&segments, &look);
        self.mark.changed_bounds(&segments, shape.as_ref(), &look)
    }

    fn cell_at(&self, at: Point) -> Option<usize> {
        let index = if self.is_radio() {
            at.y / self.cell.height
        } else {
            at.x / self.cell.width
        };
        let index = libm::floorf(index);
        (index >= 0.0 && index < self.picker.options.len() as f32).then_some(index as usize)
    }

    fn cell_rect(&self, bounds: Rect, index: usize) -> Rect {
        let Size { width, height } = self.cell;
        let (x, y) = if self.is_radio() {
            (0.0, index as f32 * height)
        } else {
            (index as f32 * width, 0.0)
        };
        Rect::from_xywh(bounds.left() + x, bounds.top() + y, width, height)
    }

    fn paint_segments(&self, ctx: &mut PaintContext, bounds: Rect, state: &Interaction) {
        let palette = ColorPalette::current();
        let top = bounds.top() + (bounds.size.height - TRACK_HEIGHT) / 2.0;
        let track = Rect::from_xywh(bounds.left(), top, bounds.size.width, TRACK_HEIGHT);
        let ink = palette.text_primary();
        ctx.fill_rounded_rect(track, TRACK_RADIUS, ink.with_opacity(0.08));
        let count = self.picker.options.len();
        let look = look();
        // At rest it is always at the same fraction of a pixel, wherever the
        // picker is.
        let (origin, segments) = if self.mark.is_at_rest() {
            (Point::ZERO, self.segments(bounds))
        } else {
            (bounds.origin, self.segments(NOWHERE))
        };
        let shape = self.shape(&segments, &look);
        // The segments that the ends of the pill are in.
        let start = bounds.left() - origin.x;
        let segment = |x: f32| (x - start) / self.cell.width;
        let ends = shape.map_or((0.0, 1.0), |shape| {
            let (first, end) = (shape.rect.left() - PILL_GAP, shape.rect.right() + PILL_GAP);
            (segment(first).max(0.0), segment(end).min(count as f32))
        });
        for index in 1..count {
            // No line next to the pill.
            if index as f32 > ends.0 - 0.99 && (index as f32) < ends.1 + 0.99 {
                continue;
            }
            let x = bounds.left() + index as f32 * self.cell.width - 0.5;
            let line = Rect::from_xywh(x, top + 6.0, 1.0, TRACK_HEIGHT - 12.0);
            ctx.fill_rect(line, ink.with_opacity(0.14));
        }
        if let Some(shape) = shape.filter(|shape| shape.lift < 1.0) {
            // The one of the lens takes its place.
            let shadow = Color::BLACK.with_opacity(0.12 * (1.0 - shape.lift.max(0.0)));
            let (pill, offset) = (shifted(shape.rect, origin), Offset::new(0.0, 0.5));
            ctx.draw_rounded_rect_shadow(pill, shape.radius, offset, 2.0, 0.0, shadow);
        }
        self.mark
            .paint_below(ctx, origin, &segments, shape.as_ref(), &look);
        for (index, (_, label)) in self.picker.options.iter().enumerate() {
            let cell = self.cell_rect(bounds, index);
            let is_in = |at: Option<Point>| at.is_some_and(|at| cell.contains(at));
            let is_free = self.chosen != Some(index) && !self.mark.is_held();
            if is_free && is_in(state.hovered) {
                let glow = Rect::from_xywh(
                    cell.left() + 2.0,
                    top + 2.0,
                    cell.size.width - 4.0,
                    TRACK_HEIGHT - 4.0,
                );
                ctx.fill_rounded_rect(glow, TRACK_RADIUS - 2.0, ink.with_opacity(0.05));
            }
            let label = fitting(label, cell.size.width - 8.0);
            let x = cell.left() + (cell.size.width - label_width(&label)) / 2.0;
            let color = state.text_color(&palette);
            draw_label(ctx, x, cell.top(), cell.size.height, &label, color);
        }
        self.mark.paint_above(ctx, origin, shape.as_ref(), &look);
        if state.focus_ring {
            let ring = Rect::from_xywh(
                track.left() - 2.0,
                track.top() - 2.0,
                track.size.width + 4.0,
                track.size.height + 4.0,
            );
            style::keyboard_focus(ctx, ring, TRACK_RADIUS + 2.0, None);
        }
    }

    fn paint_rows(&self, ctx: &mut PaintContext, bounds: Rect, state: &Interaction) {
        let palette = ColorPalette::current();
        for (index, (_, label)) in self.picker.options.iter().enumerate() {
            let row = self.cell_rect(bounds, index);
            let is_in = |at: Option<Point>| at.filter(|at| row.contains(*at));
            let state = Interaction {
                hovered: is_in(state.hovered),
                pressed: is_in(state.pressed),
                ..*state
            };
            let center = Point::new(row.left() + CIRCLE / 2.0, row.top() + row.size.height / 2.0);
            let circle = |radius: f32| {
                let side = 2.0 * radius;
                Rect::from_xywh(center.x - radius, center.y - radius, side, side)
            };
            let radius = CIRCLE / 2.0;
            let is_under = row.contains(state.give_at);
            let scale = 1.0 - if is_under { 0.1 * state.give } else { 0.0 };
            let amount = if self.chosen == Some(index) {
                self.dot.value()
            } else if self.left == Some(index) {
                (1.0 - self.dot.value()).max(0.0)
            } else {
                0.0
            };
            if amount != 1.0 {
                let radius = radius * scale;
                ctx.fill_rounded_rect(circle(radius), radius, state.face(&palette, row));
                let edge = palette.text_primary().with_opacity(0.28);
                ctx.stroke_rounded_rect(circle(radius), radius, 1.0, edge);
            }
            if amount > 0.0 {
                let accent = state.accent(&palette);
                let accent = accent.with_opacity(accent.a * (2.0 * amount).min(1.0));
                let whole = scaled(circle(radius), scale * (0.5 + 0.5 * amount));
                ctx.fill_rounded_rect(whole, whole.size.width / 2.0, accent);
                let dot = 3.0 * scale * amount;
                ctx.fill_rounded_rect(circle(dot), dot, Color::WHITE);
            }
            let x = row.left() + CIRCLE + style::CONTROL_GAP;
            let label = fitting(label, row.right() - x);
            let color = state.text_color(&palette);
            draw_label(ctx, x, row.top(), row.size.height, &label, color);
            if state.focus_ring && self.chosen.unwrap_or(0) == index {
                style::keyboard_focus(ctx, circle(radius + 3.0), radius + 3.0, None);
            }
        }
    }
}

impl<T: Clone + PartialEq + Send + Sync + 'static> Control for ChoicesControl<T> {
    fn measure(&mut self, constraints: LayoutConstraints) -> Size {
        let labels = self.picker.options.iter();
        let widest = labels.fold(0.0_f32, |widest, (_, label)| widest.max(label_width(label)));
        let count = self.picker.options.len() as f32;
        if self.is_radio() {
            let width = (CIRCLE + style::CONTROL_GAP + widest).max(constraints.min_width);
            self.cell = Size::new(width.min(constraints.max_width), ROW_HEIGHT);
            return Size::new(self.cell.width, count * ROW_HEIGHT);
        }
        let width = (count * (widest + 2.0 * SEGMENT_PADDING)).max(constraints.min_width);
        let width = width.min(constraints.max_width);
        self.cell = Size::new(width / count.max(1.0), style::control_height());
        Size::new(width, self.cell.height)
    }

    fn paint(&self, ctx: &mut PaintContext, bounds: Rect, state: &Interaction) {
        if self.is_radio() {
            self.paint_rows(ctx, bounds, state);
        } else {
            self.paint_segments(ctx, bounds, state);
        }
    }

    fn activate(&mut self, at: Option<Point>) {
        if let Some(index) = at.and_then(|at| self.cell_at(at)) {
            self.picker.choose(index);
        } else if self.picker.chosen().is_none() {
            self.picker.choose(0);
        }
    }

    fn key(&mut self, key: KeyCode) -> bool {
        let Some(last) = self.picker.options.len().checked_sub(1) else {
            return false;
        };
        let chosen = self.picker.chosen();
        let index = match key {
            KeyCode::Left | KeyCode::Up => chosen.map_or(last, |index| index.saturating_sub(1)),
            KeyCode::Right | KeyCode::Down => chosen.map_or(0, |index| (index + 1).min(last)),
            KeyCode::Home => 0,
            KeyCode::End => last,
            _ => return false,
        };
        self.picker.choose(index);
        true
    }

    fn accessibility(&self) -> AccessibilityInfo {
        let bounds = Rect::from_xywh(0.0, 0.0, 0.0, 0.0);
        let options = self.picker.options.iter().enumerate();
        let parts = options.map(|(index, (_, label))| {
            let mut properties = AccessibilityProperties::new(AccessibilityRole::RadioButton)
                .label(label.as_str())
                .actions(AccessibilityActions::ACTIVATE);
            properties.toggled = Some(self.chosen == Some(index));
            properties.position = Some((index, self.picker.options.len()));
            AccessibilityPart::new(index as u32 + 1, self.cell_rect(bounds, index), properties)
        });
        let properties = AccessibilityProperties::new(AccessibilityRole::RadioGroup)
            .label(self.picker.label.as_str());
        let mut info = AccessibilityInfo::from(properties).parts(parts.collect());
        info.focused_part = self.chosen.map(|index| index as u32 + 1);
        info
    }

    fn act(&mut self, part: u32, action: &AccessibilityAction) -> bool {
        let index = (part as usize).checked_sub(1);
        let index = index.filter(|index| *index < self.picker.options.len());
        match index {
            Some(index) if *action == AccessibilityAction::Activate => {
                self.picker.choose(index);
                true
            }
            _ => false,
        }
    }

    fn gives_way(&self) -> bool {
        self.is_radio()
    }

    fn press(&mut self, at: Point) {
        if let Some(index) = self.cell_at(at).filter(|_| !self.is_radio()) {
            let segments = self.segments(NOWHERE);
            let chosen = self.picker.chosen();
            self.mark.press(&segments, chosen, index, at);
            self.begin();
        }
    }

    fn release(&mut self, is_dropped: bool) {
        if self.mark.is_held() {
            if is_dropped {
                self.mark.drop_press();
            } else {
                self.mark.release();
            }
            self.begin();
        }
    }

    fn takes_long_press(&self) -> bool {
        !self.is_radio()
    }

    fn drag_axis(&self, at: Point) -> Option<TouchDragAxis> {
        let is_on_one = !self.is_radio() && self.cell_at(at).is_some();
        is_on_one.then_some(TouchDragAxis::Horizontal)
    }

    fn yields_drag_to_scroll(&self) -> bool {
        true
    }

    fn drag(&mut self, at: Point, phase: GesturePhase) {
        match phase {
            GesturePhase::Started => self.press(at),
            GesturePhase::Moved => {
                self.mark.drag(&self.segments(NOWHERE), at);
            }
            GesturePhase::Ended => {
                self.mark.drag(&self.segments(NOWHERE), at);
                if let Some(index) = self.mark.release() {
                    self.picker.choose(index);
                    self.begin();
                }
            }
            GesturePhase::Cancelled => self.release(false),
        }
    }

    fn outsets(&self) -> EdgeInsets {
        let mut outsets = EdgeInsets::all(4.0);
        if let Some(mark) = self.changed_by_mark() {
            let width = self.cell.width * self.picker.options.len() as f32;
            let bounds = Rect::from_xywh(0.0, 0.0, width, self.cell.height);
            let all = union(bounds, mark);
            outsets.left = outsets.left.max(-all.left());
            outsets.top = outsets.top.max(-all.top());
            outsets.right = outsets.right.max(all.right() - bounds.right());
            outsets.bottom = outsets.bottom.max(all.bottom() - bounds.bottom());
        }
        outsets
    }

    fn reads_backdrop(&self) -> bool {
        self.mark.shows_lens(&look())
    }

    fn is_moving(&self) -> bool {
        self.dot.is_active() || self.mark.is_moving()
    }

    fn advance(&mut self, elapsed: Option<Duration>) -> bool {
        let mut moved = motion::advance(&mut self.dot, elapsed);
        moved |= match elapsed {
            Some(elapsed) => {
                let (segments, chosen) = (self.segments(NOWHERE), self.picker.chosen());
                self.mark.advance(elapsed, &segments, chosen)
            }
            None => self.mark.finish(),
        };
        if !self.dot.is_active() {
            self.left = None;
        }
        moved
    }

    fn replace(&mut self, new: Self) -> bool {
        let same_options = self.picker.options.len() == new.picker.options.len()
            && (self.picker.options.iter().zip(&new.picker.options)).all(|(a, b)| a.1 == b.1);
        let same_style = self.picker.style == new.picker.style;
        let changed = self.chosen != new.chosen
            || !same_options
            || !same_style
            || self.picker.label != new.picker.label;
        if !same_style || !same_options {
            self.mark = MarkCore::default();
        }
        if !same_style {
            // What moved in the other style has no place in this one.
            self.left = None;
            self.dot = AnimatedValue::new(1.0);
        }
        if let Some(chosen) = new.chosen {
            let animates = same_options && same_style && self.chosen.is_some();
            if new.is_radio() {
                if self.chosen != Some(chosen) {
                    self.left = self.chosen.filter(|_| animates);
                    self.dot = AnimatedValue::new(if animates { 0.0 } else { 1.0 });
                    let fill = Animation::spring(Duration::from_millis(220), 0.75);
                    motion::move_to(&mut self.dot, 1.0, Some(fill));
                }
            }
        }
        let before = core::mem::replace(&mut self.chosen, new.chosen);
        self.picker = new.picker;
        if !self.is_radio() && same_style && same_options && before != self.chosen {
            let segments = self.segments(NOWHERE);
            self.mark.selection_changed(&segments, before, self.chosen);
            self.begin();
        }
        changed
    }
}

#[cfg(test)]
#[path = "picker_tests.rs"]
mod tests;
