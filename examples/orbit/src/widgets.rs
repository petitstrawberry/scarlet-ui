//! Views that draw themselves, for what the built-in ones do not offer.

use crate::{
    catalog::BODIES,
    math::{lerp, smoothstep},
    world::{Hud, Instruments, date},
};
use scarlet_ui::{
    element::{RenderElement, UpdateResult},
    prelude::*,
    renderer::PaintContext,
};
use std::{any::Any, sync::Arc, time::Duration};

pub const INK: Color = Color::rgb_f32(0.96, 0.97, 1.0);
pub fn dim(opacity: f32) -> Color {
    INK.with_opacity(opacity)
}

/// The width of a text without rounding to whole pixels.
pub fn text_width(text: &str, size: f32) -> f32 {
    scarlet_ui::measure_text_sized(text, size * 8.0).0 as f32 / 8.0
}

/// Repaints what shows it, and neither describes nor lays out anything.
#[derive(Clone)]
pub struct LiveHud(pub State<Arc<Hud>>);

impl Listenable for LiveHud {
    fn subscribe_any(&self, callback: Arc<dyn Fn() + Send + Sync>) -> SubscriptionId {
        self.0.subscribe_any(callback)
    }
    fn unsubscribe(&self, id: SubscriptionId) -> bool {
        self.0.unsubscribe(id)
    }
    fn invalidation_kind(&self) -> InvalidationKind {
        InvalidationKind::Paint
    }
}

type HudPainter = fn(&mut PaintContext<'_>, Rect, &Hud);

/// A picture of the latest frame's data.
#[derive(Clone)]
pub struct HudView {
    pub hud: LiveHud,
    pub size: Size,
    pub paint: HudPainter,
}

impl View for HudView {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| HudRenderer { view: view.clone(), size: view.size },
            |render, view| {
                render.view = view.clone();
                UpdateResult::Updated
            },
            |_| Vec::new(),
        ))
    }
    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.hud]
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct HudRenderer {
    view: HudView,
    size: Size,
}

impl ElementRenderObject for HudRenderer {
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = constraints.constrain(self.view.size);
        self.size
    }
    fn size(&self) -> Size {
        self.size
    }
    fn allows_hit_testing(&self) -> bool {
        false
    }
    fn paint(&self, context: &mut PaintContext<'_>, origin: Point) -> bool {
        let rect = Rect::new(origin, self.size);
        context.push_clip(rect);
        (self.view.paint)(context, rect, &self.view.hud.0.get());
        context.pop_clip();
        true
    }
    fn render(&mut self) {}
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Names, target marks, the flash of an explosion.
pub fn paint_overlay(ctx: &mut PaintContext<'_>, rect: Rect, hud: &Hud) {
    let origin = rect.origin;
    let place = |p: Point| Point::new(origin.x + p.x, origin.y + p.y);
    for label in &hud.labels {
        let body = &BODIES[label.body];
        let hovered = hud.hover == Some(label.body);
        let opacity = if hovered { 1.0 } else { 0.72 } * label.opacity;
        // Text sits on whole pixels, and its line has to move along with it.
        let at = place(Point::new(label.at.x.round(), label.at.y.round()));
        let r = (label.radius + 7.0).round();
        // A bent line leads from the body to its name.
        let side = (r * 0.72).round();
        let knee = Point::new(at.x + side + 10.0, at.y - side - 10.0);
        let start = Point::new(at.x + side, at.y - side);
        let color = body.color().with_opacity(opacity * 0.8);
        let end = Point::new(knee.x + if hovered { 22.0 } else { 12.0 }, knee.y);
        soft_line(ctx, &[start, knee, end], 1.0, color);
        let name = Point::new(end.x + 6.0, knee.y - 8.0);
        ctx.draw_text(name, body.name, INK.with_opacity(opacity), 13.0);
        // Its places in the flight plan.
        let mut x = name.x + text_width(body.name, 13.0) + 8.0;
        for (i, _) in hud.route.iter().enumerate().filter(|(_, stop)| **stop == label.body) {
            let number = (i + 1).to_string();
            disc(ctx, Point::new(x + 7.0, knee.y), 7.5, Color::rgb_f32(1.0, 0.27, 0.27).with_opacity(label.opacity));
            ctx.draw_text(Point::new(x + 7.0 - text_width(&number, 10.0) * 0.5, knee.y - 6.5), number, INK.with_opacity(label.opacity), 10.0);
            x += 18.0;
        }
        if hovered {
            ring(ctx, at, r, 0.0, 1.0, 1.5, body.color().with_opacity(0.9));
        }
    }
    if let Some((label, lock)) = &hud.focus {
        let color = BODIES[label.body].color();
        let opacity = label.opacity * smoothstep(0.0, 0.35, *lock);
        let r = (label.radius * 1.16 + 12.0) * lerp(2.1, 1.0, *lock);
        let turn = (1.0 - lock) * 0.35;
        for quarter in 0..4 {
            let start = turn + quarter as f32 * 0.25 + 0.125 - 0.032;
            ring(ctx, place(label.at), r, start, 0.064, 2.0, color.with_opacity(opacity * 0.95));
        }
        ring(ctx, place(label.at), r + 7.0, 0.0, 1.0, 1.0, color.with_opacity(opacity * 0.16));
    }
    if let Some(flight) = &hud.flight {
        paint_flight(ctx, rect, flight);
    }
    if hud.flash > 0.002 {
        ctx.fill_rect(rect, Color::rgba_f32(1.0, 0.97, 0.94, hud.flash.min(1.0)));
    }
}

/// Time in the largest unit that leaves a number above one.
pub fn duration(minutes: f32) -> String {
    let (value, unit) = match minutes {
        m if m < 1.0 => (m * 60.0, "s"),
        m if m < 90.0 => (m, "min"),
        m if m < 60.0 * 48.0 => (m / 60.0, "hours"),
        m if m < 60.0 * 24.0 * 700.0 => (m / 1440.0, "days"),
        m => (m / 525_960.0, "years"),
    };
    format!("{} {unit}", grouped(value, if value < 10.0 { 1 } else { 0 }))
}

/// How far it still is, and what that means for others who travel.
fn paint_flight(ctx: &mut PaintContext<'_>, rect: Rect, flight: &Instruments) {
    let ink = |opacity: f32| INK.with_opacity(opacity * flight.opacity);
    let to = &BODIES[flight.to];
    let width = (rect.width() - 56.0).min(560.0);
    let left = rect.left() + (rect.width() - width) * 0.5;
    let y = rect.bottom() - 118.0;
    // Bright planets pass behind the instruments.
    // Thin strips, because the steps of a gradient show on a large disc.
    const STRIP: f32 = 4.0;
    for i in 0..65 {
        let up = 260.0 - i as f32 * STRIP;
        let shade = smoothstep(260.0, 120.0, up) * 0.66 * flight.opacity;
        let strip = Rect::from_xywh(rect.left(), rect.bottom() - up, rect.width(), STRIP);
        ctx.fill_rect(strip, Color::rgba_f32(0.0, 0.0, 0.02, shade));
    }
    let center = rect.left() + rect.width() * 0.5;
    let mut middle = |y: f32, text: String, size: f32, color: Color| {
        ctx.draw_text(Point::new(center - text_width(&text, size) * 0.5, y), text, color, size);
    };
    let Some(from) = flight.from.map(|body| &BODIES[body]) else {
        middle(y, format!("To the start, {}", to.name), 22.0, ink(0.95));
        return;
    };
    let whole = (from.au - to.au).abs();
    let rest = whole * (1.0 - flight.progress);
    middle(y - 44.0, format!("{} AU", grouped(rest, 2)), 34.0, ink(1.0));
    // One AU is 8.317 light minutes. Voyager 1 needs 102 days for it.
    let light = duration(whole * 8.317);
    let probe = duration(whole * 101.9 * 1440.0);
    middle(y + 34.0, format!("Light takes {light}   ·   Voyager 1 takes {probe}   ·   you, {:.0} s", flight.seconds.ceil()), 12.5, ink(0.72));

    let names = [text_width(from.name, 13.0), text_width(to.name, 13.0)];
    ctx.draw_text(Point::new(left, y + 4.0), from.name, ink(0.8), 13.0);
    ctx.draw_text(Point::new(left + width - names[1], y + 4.0), to.name, ink(1.0), 13.0);
    let (a, b) = (left + names[0] + 16.0, left + width - names[1] - 16.0);
    let line = y + 12.0;
    let now = lerp(a, b, flight.progress);
    ctx.fill_rounded_rect(Rect::from_xywh(a, line - 1.0, b - a, 2.0), 1.0, ink(0.22));
    ctx.fill_rounded_rect(Rect::from_xywh(a, line - 1.0, (now - a).max(0.1), 2.0), 1.0, to.color().with_opacity(flight.opacity));
    disc(ctx, Point::new(now, line), 8.0, to.color().with_opacity(0.30 * flight.opacity));
    disc(ctx, Point::new(now, line), 4.0, ink(1.0));
}

/// Part of a circle, measured in turns clockwise from the top.
pub fn ring(ctx: &mut PaintContext<'_>, center: Point, r: f32, start: f32, turns: f32, width: f32, color: Color) {
    if turns <= 0.0 || r <= 0.0 || color.a <= 0.002 {
        return;
    }
    if turns >= 0.999 {
        let out = r + width * 0.5;
        ctx.stroke_rounded_rect(
            Rect::from_xywh(center.x - out, center.y - out, out * 2.0, out * 2.0),
            out,
            width,
            color,
        );
        return;
    }
    let steps = ((turns * r * 0.9) as usize).clamp(6, 120);
    let line: Vec<_> = (0..=steps)
        .map(|i| {
            let angle = (start + turns * i as f32 / steps as f32 - 0.25) * std::f32::consts::TAU;
            Point::new(center.x + r * angle.cos(), center.y + r * angle.sin())
        })
        .collect();
    soft_line(ctx, &line, width, color);
}

/// A disc with a smooth edge, which rounded rectangles have and paths do not.
fn disc(ctx: &mut PaintContext<'_>, center: Point, r: f32, color: Color) {
    ctx.fill_rounded_rect(Rect::from_xywh(center.x - r, center.y - r, r * 2.0, r * 2.0), r, color);
}

/// A line through some points with round ends and smooth edges.
///
/// The GPU fills a path without antialiasing. The edge is therefore made of
/// outlines around each other, each a little fainter than the one inside it.
/// None of them overlap, so a translucent line has no darker joints.
///
/// The renderer cuts a path into triangles at the height of each of its points,
/// all the way across. Short pieces need far fewer than a long path that comes
/// back on itself, and a frame has room for a limited number.
fn soft_line(ctx: &mut PaintContext<'_>, line: &[Point], width: f32, color: Color) {
    const SOFT: f32 = 0.45;
    const LEVELS: usize = 3;
    const PIECE: usize = 6;
    const CAP: usize = 6;
    let last = line.len() - 1;
    let along = |a: Point, b: Point| {
        let (x, y) = (b.x - a.x, b.y - a.y);
        let long = (x * x + y * y).sqrt().max(1e-6);
        (x / long, y / long)
    };
    // The way across the line at every point, longer where it bends.
    let across: Vec<_> = (0..=last)
        .map(|i| {
            let before = along(line[i.max(1) - 1], line[i.max(1)]);
            let after = along(line[i.min(last - 1)], line[i.min(last - 1) + 1]);
            let (x, y) = (before.0 + after.0, before.1 + after.1);
            let fit = 2.0 / (x * x + y * y).max(0.5);
            (-y * fit, x * fit)
        })
        .collect();
    let outline = |d: f32| {
        let at = |i: usize, d: f32| Point::new(line[i].x + across[i].0 * d, line[i].y + across[i].1 * d);
        let cap = |i: usize, side: f32| {
            (1..CAP).map(move |k| (k as f32 / CAP as f32 * std::f32::consts::PI).sin_cos()).map(move |(s, c)| (i, side, s, c))
        };
        let round = |(i, side, s, c): (usize, f32, f32, f32)| {
            let (x, y) = (across[i].0 * side * d, across[i].1 * side * d);
            Point::new(line[i].x + x * c + y * s, line[i].y + y * c - x * s)
        };
        let mut out: Vec<_> = (0..=last).map(|i| at(i, d)).collect();
        out.extend(cap(last, 1.0).map(round));
        out.extend((0..=last).rev().map(|i| at(i, -d)));
        out.extend(cap(0, -1.0).map(round));
        out.push(out[0]);
        out
    };
    let half = width * 0.5;
    let soft = SOFT.min(half - 0.01);
    let edge = |level: usize| half + soft - 2.0 * soft * level as f32 / LEVELS as f32;
    let mut inner = outline(edge(0));
    for level in 0..LEVELS {
        let outer = std::mem::replace(&mut inner, outline(edge(level + 1)));
        let cover = (level as f32 + 0.5) / LEVELS as f32;
        let color = Color { a: color.a * cover, ..color };
        for from in (0..outer.len() - 1).step_by(PIECE) {
            let to = (from + PIECE).min(outer.len() - 1);
            let piece: Vec<_> = outer[from..=to].iter().chain(inner[from..=to].iter().rev()).copied().collect();
            ctx.fill_path(piece, color);
        }
    }
    // One side of the outline, a cap, the other side backward, and a cap.
    let back = last + CAP;
    for from in (0..last).step_by(PIECE) {
        let to = (from + PIECE).min(last);
        let other = &inner[back + last - to..=back + last - from];
        ctx.fill_path([&inner[from..=to], other].concat(), color);
    }
    ctx.fill_path(inner[last..=back].to_vec(), color);
    ctx.fill_path(inner[back + last..].to_vec(), color);
}

pub fn paint_date(ctx: &mut PaintContext<'_>, rect: Rect, hud: &Hud) {
    ctx.draw_text(rect.origin, date(hud.days), INK, 14.0);
    let rate = if hud.rate < 0.05 { "paused".into() } else { format!("{:.1} days / s", hud.rate) };
    ctx.draw_text(Point::new(rect.left(), rect.top() + 18.0), rate, dim(0.55), 11.0);
}

pub fn paint_telemetry(ctx: &mut PaintContext<'_>, rect: Rect, hud: &Hud) {
    if hud.frame_times.is_empty() {
        return;
    }
    let count = hud.frame_times.len();
    let mean = hud.frame_times.iter().sum::<f32>() / count as f32;
    let text = format!("{:.0} fps", 1000.0 / mean.max(0.1));
    ctx.draw_text(rect.origin, text, INK, 15.0);
    let detail = format!("{:.1} ms  ·  {} draws  ·  {}k triangles", mean, hud.draws, hud.triangles / 1000);
    ctx.draw_text(Point::new(rect.left(), rect.top() + 20.0), detail, dim(0.6), 11.0);
    let step = rect.width() / crate::world::HISTORY as f32;
    for (i, ms) in hud.frame_times.iter().enumerate() {
        let h = (ms / 33.3 * 34.0).clamp(1.0, 34.0);
        let color = if *ms < 20.0 { Color::rgb_f32(0.45, 0.95, 0.72) } else { Color::rgb_f32(1.0, 0.55, 0.42) };
        let bar = Rect::from_xywh(rect.left() + i as f32 * step, rect.bottom() - h, step * 0.62, h);
        ctx.fill_rect(bar, color.with_opacity(0.85));
    }
}

/// A line of text with room between its letters.
#[derive(Clone, PartialEq)]
pub struct Tracked {
    pub text: String,
    pub size: f32,
    pub tracking: f32,
    pub color: Color,
}

impl Tracked {
    pub fn caps(text: &str, color: Color) -> Self {
        Self { text: text.to_uppercase(), size: 10.5, tracking: 1.7, color }
    }
    fn width(&self) -> f32 {
        let gaps = self.text.chars().count().saturating_sub(1) as f32;
        self.text.chars().map(|c| text_width(&c.to_string(), self.size)).sum::<f32>() + gaps * self.tracking
    }
}

impl View for Tracked {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| TrackedRenderer { view: view.clone(), size: Size::ZERO },
            |render, view| {
                if render.view == *view {
                    return UpdateResult::NoChange;
                }
                render.view = view.clone();
                UpdateResult::Updated
            },
            |_| Vec::new(),
        ))
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct TrackedRenderer {
    view: Tracked,
    size: Size,
}

impl ElementRenderObject for TrackedRenderer {
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        let height = scarlet_ui::graphics::line_height_sized(self.view.size) as f32;
        self.size = constraints.constrain(Size::new(self.view.width().ceil(), height));
        self.size
    }
    fn update_needs_layout(&self) -> bool {
        true
    }
    fn size(&self) -> Size {
        self.size
    }
    fn paint(&self, context: &mut PaintContext<'_>, origin: Point) -> bool {
        let mut x = origin.x;
        for c in self.view.text.chars() {
            let c = c.to_string();
            let width = text_width(&c, self.view.size);
            context.draw_text(Point::new(x, origin.y), c, self.view.color, self.view.size);
            x += width + self.view.tracking;
        }
        true
    }
    fn render(&mut self) {}
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// A number that runs to its value, alone or inside a gauge.
#[derive(Clone, PartialEq)]
pub struct Meter {
    pub value: f32,
    pub decimals: usize,
    pub unit: &'static str,
    pub size: f32,
    pub color: Color,
    /// How full the gauge around the number is, if there is one.
    pub gauge: Option<f32>,
    pub frame: Size,
}

impl Meter {
    pub fn number(value: f32, decimals: usize, unit: &'static str, width: f32) -> Self {
        Self {
            value,
            decimals,
            unit,
            size: 17.0,
            color: INK,
            gauge: None,
            frame: Size::new(width, 24.0),
        }
    }
    pub fn gauge(value: f32, decimals: usize, unit: &'static str, full: f32, color: Color) -> Self {
        Self {
            value,
            decimals,
            unit,
            size: 15.0,
            color,
            gauge: Some(full.clamp(0.0, 1.0)),
            frame: Size::new(76.0, 76.0),
        }
    }
}

impl View for Meter {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            MeterRenderer::new,
            MeterRenderer::update,
            |_| Vec::new(),
        ))
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct MeterRenderer {
    view: Meter,
    value: AnimatedValue<f32>,
    full: AnimatedValue<f32>,
    size: Size,
}

impl MeterRenderer {
    fn new(view: &Meter) -> Self {
        let mut this = Self {
            view: view.clone(),
            value: AnimatedValue::new(0.0),
            full: AnimatedValue::new(0.0),
            size: view.frame,
        };
        this.run();
        this
    }
    fn run(&mut self) {
        let fill = Animation::spring(Duration::from_millis(1700), 0.68);
        self.value.retarget(self.view.value, Some(Animation::ease_out(Duration::from_millis(1300))));
        self.full.retarget(self.view.gauge.unwrap_or(0.0), Some(fill));
    }
    fn update(&mut self, view: &Meter) -> UpdateResult {
        if self.view == *view {
            return UpdateResult::NoChange;
        }
        if self.view.unit != view.unit {
            // Nothing leads from kilometers to degrees.
            self.value = AnimatedValue::new(0.0);
        }
        self.view = view.clone();
        self.run();
        UpdateResult::Updated
    }
}

impl ElementRenderObject for MeterRenderer {
    fn update_needs_layout(&self) -> bool {
        true
    }
    fn has_visual_animation(&self) -> bool {
        self.value.is_active() || self.full.is_active()
    }
    fn advance_visual_animation(&mut self, delta: Duration) -> bool {
        self.value.advance(delta) | self.full.advance(delta)
    }
    fn finish_visual_animation(&mut self) -> bool {
        self.value.finish() | self.full.finish()
    }
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = constraints.constrain(self.view.frame);
        self.size
    }
    fn size(&self) -> Size {
        self.size
    }
    fn paint(&self, ctx: &mut PaintContext<'_>, origin: Point) -> bool {
        let view = &self.view;
        let number = grouped(self.value.value(), view.decimals);
        let width = text_width(&number, view.size);
        if view.gauge.is_none() {
            ctx.draw_text(origin, number, view.color, view.size);
            let unit = Point::new(origin.x + width + 4.0, origin.y + view.size * 0.34);
            ctx.draw_text(unit, view.unit, dim(0.5), 11.0);
            return true;
        }
        let center = Point::new(origin.x + self.size.width * 0.5, origin.y + self.size.height * 0.5);
        let r = self.size.width.min(self.size.height) * 0.5 - 4.0;
        // Open at the bottom, like the gauge of a machine.
        ring(ctx, center, r, -0.375, 0.75, 4.0, dim(0.12));
        let full = self.full.value().clamp(0.0, 1.0);
        ring(ctx, center, r, -0.375, 0.75 * full, 4.0, view.color);
        let end = (-0.375 + 0.75 * full - 0.25) * std::f32::consts::TAU;
        let tip = Point::new(center.x + r * end.cos(), center.y + r * end.sin());
        disc(ctx, tip, 6.5, view.color.with_opacity(0.28));
        disc(ctx, tip, 3.4, INK);
        ctx.draw_text(Point::new(center.x - width * 0.5, center.y - view.size * 0.78), number, INK, view.size);
        let unit = text_width(view.unit, 10.0);
        ctx.draw_text(Point::new(center.x - unit * 0.5, center.y + 8.0), view.unit, dim(0.55), 10.0);
        true
    }
    fn render(&mut self) {}
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// `-1234.5` as `−1 234.5`.
pub fn grouped(value: f32, decimals: usize) -> String {
    let text = format!("{:.*}", decimals, value.abs());
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let mut out = String::new();
    if value < 0.0 && text.bytes().any(|b| (b'1'..=b'9').contains(&b)) {
        out.push('−');
    }
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(' ');
        }
        out.push(digit);
    }
    if !fraction.is_empty() {
        out.push('.');
        out.push_str(fraction);
    }
    out
}
