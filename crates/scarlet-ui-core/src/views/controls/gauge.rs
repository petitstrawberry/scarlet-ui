use super::label_width;
use crate::accessibility::{
    AccessibilityInfo, AccessibilityProperties, AccessibilityRange, AccessibilityRole,
};
use crate::animation::{Animated, Animation};
use crate::color::{AdaptiveColor, Color, ColorPalette};
use crate::element::{
    Element, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::geometry::{Point, Rect, Size};
use crate::graphics::TextMeasure;
use crate::renderer::PaintContext;
use crate::view::View;
use crate::views::text_fit::{Truncation, shorten};
use crate::views::{motion, style};
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;
use core::f32::consts::PI;
use core::ops::RangeInclusive;
use core::time::Duration;

const TRACK: f32 = 6.0;
const LABEL_SIZE: f32 = 13.0;
const LINE: f32 = 18.0;
const LINE_GAP: f32 = 5.0;
/// The width of a circular gauge, its height, and that without a label. The ring
/// is open at the bottom, so it is not as high as it is wide.
const DIAL: f32 = 76.0;
const DIAL_HEIGHT: f32 = 82.0;
const RING_HEIGHT: f32 = 67.0;
/// A circular gauge begins here, clockwise from the right, and goes this far.
const START: f32 = 135.0;
const SWEEP: f32 = 270.0;

/// The shape of a [`Gauge`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum GaugeStyle {
    /// A bar below the label and the value.
    #[default]
    Linear,
    /// A ring that is open at the bottom, around the value.
    Circular,
}

/// Shows where a value is within a range, such as the use of memory.
///
/// For work that goes on until it is done, use a
/// [`ProgressView`](crate::views::ProgressView).
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let used = 71.0;
/// let view = Gauge::new(used)
///     .range(0.0..=100.0)
///     .label("Memory")
///     .value_text(format!("{used} %"))
///     .band(0.0..=60.0, SystemColor::Green)
///     .band(60.0..=85.0, SystemColor::Orange)
///     .band(85.0..=100.0, SystemColor::Red)
///     .style(GaugeStyle::Circular);
/// ```
#[derive(Clone)]
pub struct Gauge {
    value: f32,
    min: f32,
    max: f32,
    label: String,
    text: String,
    bands: Vec<(f32, f32, AdaptiveColor)>,
    style: GaugeStyle,
}

impl Gauge {
    /// A gauge from 0 to 1.
    pub fn new(value: f32) -> Self {
        Self {
            value,
            min: 0.0,
            max: 1.0,
            label: String::new(),
            text: String::new(),
            bands: Vec::new(),
            style: GaugeStyle::Linear,
        }
    }

    /// The values at both ends.
    pub fn range(mut self, range: RangeInclusive<f32>) -> Self {
        (self.min, self.max) = (*range.start(), *range.end());
        self
    }

    /// What is measured.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// The value in words or with its unit. Keep it short in a circular gauge.
    pub fn value_text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    /// Give a part of the range a color. It shows faintly on the track, and the
    /// gauge has the color of the part that the value is in. Color alone does
    /// not say it to everybody, so say in the text what matters.
    pub fn band(mut self, range: RangeInclusive<f32>, color: impl Into<AdaptiveColor>) -> Self {
        self.bands
            .push((*range.start(), *range.end(), color.into()));
        self
    }

    pub fn style(mut self, style: GaugeStyle) -> Self {
        self.style = style;
        self
    }

    /// Where a value is, from 0 to 1.
    fn part(&self, value: f32) -> f32 {
        let part = (value - self.min) / (self.max - self.min);
        if part.is_finite() {
            part.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    fn color(&self, palette: &ColorPalette) -> Color {
        // Beyond the range, the gauge shows its end.
        let value = self.value.min(self.max).max(self.min);
        let found = (self.bands.iter()).find(|(from, to, _)| *from <= value && value <= *to);
        found.map_or_else(|| palette.primary(), |(_, _, color)| color.current())
    }

    fn has_heading(&self) -> bool {
        !self.label.is_empty() || !self.text.is_empty()
    }
}

impl View for Gauge {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| GaugeRenderObject {
                shown: Animated::new(view.part(view.value)),
                look: view.look(),
                view: view.clone(),
                size: Size::ZERO,
                needs_layout: true,
            },
            GaugeRenderObject::show,
            |_| Vec::new(),
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The colors that a gauge was drawn with.
type Look = (Color, Vec<(f32, f32, Color)>);

impl Gauge {
    fn look(&self) -> Look {
        let bands = self.bands.iter();
        let bands = bands.map(|(from, to, color)| (*from, *to, color.current()));
        (self.color(&ColorPalette::current()), bands.collect())
    }
}

struct GaugeRenderObject {
    view: Gauge,
    look: Look,
    /// The part that is filled, on its way to the value.
    shown: Animated<f32>,
    size: Size,
    needs_layout: bool,
}

impl GaugeRenderObject {
    fn show(&mut self, view: &Gauge) -> UpdateResult {
        let look = view.look();
        let part = view.part(view.value);
        let is_same = *self.shown.target() == part
            && self.look == look
            && self.view.label == view.label
            && self.view.text == view.text
            && self.view.style == view.style
            && (self.view.min, self.view.max) == (view.min, view.max);
        let size = self.natural_size();
        self.view = view.clone();
        if is_same {
            return UpdateResult::NoChange;
        }
        self.look = look;
        self.needs_layout = self.natural_size() != size;
        let length = match view.style {
            GaugeStyle::Linear => self.size.width,
            GaugeStyle::Circular => self.size.width * 2.0,
        };
        // Less than a pixel is not worth any frames.
        let glide = ((part - self.shown.value()) * length).abs() >= 1.0;
        let glide = glide.then(|| Animation::ease_out(Duration::from_millis(250)));
        motion::move_to(&mut self.shown, part, glide);
        UpdateResult::Updated
    }

    fn natural_size(&self) -> Size {
        match self.view.style {
            GaugeStyle::Linear => {
                let heading = if self.view.has_heading() {
                    LINE + LINE_GAP
                } else {
                    0.0
                };
                Size::new(200.0, heading + TRACK)
            }
            GaugeStyle::Circular if self.view.label.is_empty() => Size::new(DIAL, RING_HEIGHT),
            GaugeStyle::Circular => Size::new(DIAL, DIAL_HEIGHT),
        }
    }

    fn paint_linear(&self, ctx: &mut PaintContext, bounds: Rect, palette: &ColorPalette) {
        let view = &self.view;
        let height = self.natural_size().height;
        let top = bounds.top() + (bounds.size.height - height).max(0.0) / 2.0;
        if view.has_heading() {
            let text = fit(&view.text, LABEL_SIZE, bounds.size.width);
            let value_width = width_of(&text, LABEL_SIZE);
            let x = bounds.right() - value_width;
            let gap = if text.is_empty() { 0.0 } else { 8.0 };
            let label = fit(&view.label, LABEL_SIZE, x - gap - bounds.left());
            let y = top + style::control_text_y(LINE, LABEL_SIZE);
            let left = Point::new(bounds.left(), y);
            ctx.draw_text(left, label, palette.text_primary(), LABEL_SIZE);
            let color = palette.text_secondary();
            ctx.draw_text(Point::new(x, y), text, color, LABEL_SIZE);
        }
        let width = bounds.size.width;
        let track = Rect::from_xywh(bounds.left(), top + height - TRACK, width, TRACK);
        style::track(ctx, track, track_color(palette));
        ctx.push_rounded_clip(track, TRACK / 2.0);
        for (from, to, color) in &self.look.1 {
            let (from, to) = (view.part(*from) * width, view.part(*to) * width);
            let part = Rect::from_xywh(track.left() + from, track.top(), to - from, TRACK);
            ctx.fill_rect(part, color.with_opacity(color.a * FAINT));
        }
        ctx.pop_clip();
        let filled = self.shown.value() * width;
        if filled > 0.0 {
            // A round end needs its height, also for a small value.
            let filled = filled.max(TRACK.min(width));
            let part = Rect::from_xywh(track.left(), track.top(), filled, TRACK);
            style::track(ctx, part, self.look.0);
        }
    }

    fn paint_circular(&self, ctx: &mut PaintContext, bounds: Rect, palette: &ColorPalette) {
        let view = &self.view;
        let natural = self.natural_size();
        let scale = (bounds.size.width / natural.width).min(bounds.size.height / natural.height);
        let width = 7.0 * scale;
        let radius = (DIAL * scale - width) / 2.0;
        let top = bounds.center().y - natural.height * scale / 2.0;
        let center = Point::new(bounds.center().x, top + DIAL * scale / 2.0);
        if radius <= 0.0 {
            return;
        }
        let arc = |ctx: &mut PaintContext, from: f32, to: f32, color: Color| {
            let start = (START + from * SWEEP).to_radians();
            let sweep = ((to - from) * SWEEP).to_radians();
            ctx.stroke_arc(center, radius, start, sweep, width, color);
        };
        arc(ctx, 0.0, 1.0, track_color(palette));
        // As on a bar, the parts touch each other. The first one that has a value
        // gives it its color, so it is drawn last.
        for (from, to, color) in self.look.1.iter().rev() {
            // Below the part before it, so that nothing shows between them.
            let touches = self.look.1.iter().any(|(_, end, _)| end == from);
            let below = if touches {
                0.5 / (radius * SWEEP.to_radians())
            } else {
                0.0
            };
            let (from, to) = (view.part(*from), view.part(*to));
            if to > from {
                let color = color.with_opacity(color.a * FAINT);
                let color = color.blend_over(track_color(palette));
                let part = ring_part(center, radius, width / 2.0, (from - below).max(0.0), to);
                ctx.fill_path(part, color);
            }
        }
        if self.shown.value() > 0.0 {
            arc(ctx, 0.0, self.shown.value(), self.look.0);
        }
        let line = |ctx: &mut PaintContext, y: f32, text: &str, size: f32, room: f32, color| {
            let text = fit(text, size, room);
            let x = center.x - width_of(&text, size) / 2.0;
            let height = size * 1.4;
            let y = y - height / 2.0 + style::control_text_y(height, size);
            ctx.draw_text(Point::new(x, y), text, color, size);
        };
        let inside = 2.0 * (radius - width / 2.0) - 6.0 * scale;
        let color = palette.text_primary();
        line(ctx, center.y, &view.text, 17.0 * scale, inside, color);
        let y = top + (DIAL_HEIGHT - 8.0) * scale;
        let color = palette.text_secondary();
        line(ctx, y, &view.label, 11.0 * scale, bounds.size.width, color);
    }
}

/// The outline of a part of the ring. It is cut off straight, except at the ends
/// of the ring, which are round.
fn ring_part(center: Point, radius: f32, half: f32, from: f32, to: f32) -> Vec<Point> {
    let angle = |part: f32| (START + part * SWEEP).to_radians();
    let mut path = Vec::new();
    let mut arc = |center: Point, radius: f32, start: f32, turn: f32| {
        let steps = libm::ceilf(turn.abs() * libm::sqrtf(radius) * 1.5).max(1.0);
        for step in 0..=steps as usize {
            let (sin, cos) = libm::sincosf(start + turn * step as f32 / steps);
            path.push(Point::new(center.x + radius * cos, center.y + radius * sin));
        }
    };
    let on_ring = |angle: f32| {
        let (sin, cos) = libm::sincosf(angle);
        Point::new(center.x + radius * cos, center.y + radius * sin)
    };
    let (start, end) = (angle(from), angle(to));
    arc(center, radius + half, start, end - start);
    if to >= 1.0 {
        arc(on_ring(end), half, end, PI);
    }
    arc(center, radius - half, end, start - end);
    if from <= 0.0 {
        arc(on_ring(start), half, start + PI, PI);
    }
    path
}

/// How much of a color shows on the track.
const FAINT: f32 = 0.28;

fn track_color(palette: &ColorPalette) -> Color {
    let section = style::surface_color(palette, style::SurfaceRole::Section);
    let mark = palette.text_primary().with_opacity(0.09);
    mark.blend_over(section)
}

fn width_of(text: &str, size: f32) -> f32 {
    if text.is_empty() {
        0.0
    } else {
        TextMeasure::new(text, size).size(text).0 as f32
    }
}

fn fit(text: &str, size: f32, room: f32) -> String {
    shorten(text, &TextMeasure::new(text, size), room, Truncation::Tail)
}

impl ElementRenderObject for GaugeRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_visual_animation(&self) -> bool {
        self.shown.is_active()
    }

    fn advance_visual_animation(&mut self, elapsed: Duration) -> bool {
        self.shown.advance(elapsed)
    }

    fn finish_visual_animation(&mut self) -> bool {
        self.shown.finish()
    }

    fn update_needs_layout(&self) -> bool {
        self.needs_layout
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        let mut size = self.natural_size();
        match self.view.style {
            GaugeStyle::Linear if constraints.max_width.is_finite() => {
                size.width = constraints.max_width;
            }
            GaugeStyle::Linear => {
                let words = label_width(&self.view.label) + label_width(&self.view.text);
                size.width = size.width.max(words + 16.0);
            }
            GaugeStyle::Circular => {}
        }
        self.needs_layout = false;
        self.size = constraints.constrain(size);
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {}

    fn paint(&self, ctx: &mut PaintContext, origin: Point) -> bool {
        let palette = ColorPalette::current();
        let bounds = Rect::new(origin, self.size);
        match self.view.style {
            GaugeStyle::Linear => self.paint_linear(ctx, bounds, &palette),
            GaugeStyle::Circular => self.paint_circular(ctx, bounds, &palette),
        }
        true
    }

    fn accessibility(&self) -> Option<AccessibilityInfo> {
        let view = &self.view;
        let mut properties = AccessibilityProperties::new(AccessibilityRole::Meter)
            .label(view.label.as_str())
            .value(view.text.as_str());
        properties.range = Some(AccessibilityRange {
            value: view.value,
            min: view.min,
            max: view.max,
            step: 0.0,
        });
        Some(properties.into())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
