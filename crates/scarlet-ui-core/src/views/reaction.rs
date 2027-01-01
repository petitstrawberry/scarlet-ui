//! How controls answer to a press: they swell and wobble like a drop of glass.
//!
//! Both parts here keep nothing while they rest, so that a control that is not
//! being touched costs no more than a pointer that is empty.

use crate::animation::{Animatable, Animated, Animation, current_transaction};
use crate::color::{Color, ColorPalette, ColorScheme};
use crate::environment::EnvironmentKey;
use crate::geometry::{Affine, EdgeInsets, Offset, Point, Rect, Size};
use crate::glass::{GlassLens, GlassQuality, glass_quality};
use crate::input_environment::{InteractionMode, current_input_environment};
use crate::renderer::{PaintCommand, PaintContext};
use crate::system_preferences::ReduceMotion;
use alloc::boxed::Box;
use alloc::rc::Rc;
use core::time::Duration;

const fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

/// A press is shown at least this long, so that a quick tap is seen as well.
const SHORTEST_PRESS: Duration = ms(90);
/// Longer frames are taken in parts, so that a late one leads to the same end.
const LONGEST_STEP: Duration = ms(16);
const GLOW_FADE: Animation = Animation::ease_out(ms(220));

/// The reaction of one control to being held down.
#[derive(Default)]
pub(crate) struct Press(Option<Box<PressMotion>>);

struct PressMotion {
    /// 0 at rest and 1 while held. Width and height come back at different
    /// speeds, which makes the control wobble.
    width: Animated<f32>,
    height: Animated<f32>,
    glow: Animated<f32>,
    pressed: bool,
    /// Time since the press began.
    shown: Duration,
    /// The motion back has begun.
    relaxes: bool,
}

impl PressMotion {
    fn springs_are_active(&self) -> bool {
        self.width.is_active() || self.height.is_active() || self.glow.is_active()
    }
}

impl Press {
    /// Tell whether the control is held down now.
    pub(crate) fn set(&mut self, pressed: bool) {
        // Where motion is reduced only the light answers.
        self.hold(pressed, !ReduceMotion::current());
    }

    /// The same for something that lights up and never grows.
    pub(crate) fn set_light(&mut self, pressed: bool) {
        self.hold(pressed, false);
    }

    fn hold(&mut self, pressed: bool, grows: bool) {
        if current_transaction().disables_animations {
            self.0 = None;
            return;
        }
        if !pressed {
            if let Some(motion) = &mut self.0 {
                motion.pressed = false;
            }
            return;
        }
        let motion = self.0.get_or_insert_with(|| {
            Box::new(PressMotion {
                width: Animated::new(0.0),
                height: Animated::new(0.0),
                glow: Animated::new(1.0),
                pressed: false,
                shown: Duration::ZERO,
                relaxes: false,
            })
        });
        if core::mem::replace(&mut motion.pressed, true) {
            return;
        }
        motion.shown = Duration::ZERO;
        motion.relaxes = false;
        if grows {
            motion
                .width
                .retarget(1.0, Some(Animation::spring(ms(240), 0.8)));
            motion
                .height
                .retarget(1.0, Some(Animation::spring(ms(270), 0.75)));
        }
        // The light comes at once, before anything has moved.
        motion.glow = Animated::new(1.0);
    }

    /// Whether this needs time. A control that is held and has grown does not.
    pub(crate) fn is_moving(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|motion| motion.springs_are_active() || !motion.pressed)
    }

    /// Return whether anything looks different.
    pub(crate) fn advance(&mut self, elapsed: Duration) -> bool {
        in_steps(elapsed, |step| self.step(step))
    }

    fn step(&mut self, elapsed: Duration) -> bool {
        let Some(motion) = &mut self.0 else {
            return false;
        };
        if !motion.pressed && !motion.relaxes && motion.shown >= SHORTEST_PRESS {
            motion.relaxes = true;
            motion
                .width
                .retarget(0.0, Some(Animation::spring(ms(360), 0.50)));
            motion
                .height
                .retarget(0.0, Some(Animation::spring(ms(420), 0.46)));
            motion.glow.retarget(0.0, Some(GLOW_FADE));
        }
        // A press that was over at once shows from here on.
        let mut changed = !motion.pressed && motion.shown.is_zero();
        motion.shown = motion.shown.saturating_add(elapsed);
        changed |= motion.width.advance(elapsed);
        changed |= motion.height.advance(elapsed);
        changed |= motion.glow.advance(elapsed);
        if motion.relaxes && !motion.springs_are_active() {
            self.0 = None;
            changed = true;
        }
        changed
    }

    /// Go to where the motion leads at once.
    pub(crate) fn finish(&mut self) -> bool {
        if !self.is_moving() {
            return false;
        }
        if let Some(motion) = self.0.as_mut().filter(|motion| motion.pressed) {
            motion.width.finish();
            motion.height.finish();
            motion.glow.finish();
        } else {
            self.0 = None;
        }
        true
    }

    /// How bright the control is lit, between 0 and 1.
    pub(crate) fn glow(&self) -> f32 {
        self.0
            .as_ref()
            // A press that is over before a frame begins to show in the next.
            .filter(|motion| motion.pressed || !motion.shown.is_zero())
            .map_or(0.0, |motion| motion.glow.value().clamp(0.0, 1.0))
    }

    /// The bounds of something that grows by `growth` points in each direction.
    pub(crate) fn grown(&self, bounds: Rect, growth: f32) -> Rect {
        let Some(motion) = &self.0 else {
            return bounds;
        };
        let extra = Size::new(
            motion.width.value() * growth,
            motion.height.value() * growth,
        );
        inflated(bounds, extra.width, extra.height)
    }

    /// How far that reaches beyond the bounds, on every side.
    pub(crate) fn outsets(&self, growth: f32) -> EdgeInsets {
        let Some(motion) = &self.0 else {
            return EdgeInsets::ZERO;
        };
        // And a pixel for soft edges.
        let side = |amount: f32| {
            if amount > 0.0 {
                amount * growth * 0.5 + 1.0
            } else {
                0.0
            }
        };
        let (x, y) = (side(motion.width.value()), side(motion.height.value()));
        EdgeInsets::new(x, y, x, y)
    }
}

/// Advance in short steps until nothing changes any more.
fn in_steps(mut elapsed: Duration, mut step: impl FnMut(Duration) -> bool) -> bool {
    let mut changed = false;
    while !elapsed.is_zero() {
        let part = elapsed.min(LONGEST_STEP);
        if !step(part) {
            break;
        }
        changed = true;
        elapsed -= part;
    }
    changed
}

/// How many points a button becomes larger while it is held. Large ones would
/// jump if this were a factor.
pub(crate) fn button_growth(size: Size, is_round: bool) -> f32 {
    let side = size.width.min(size.height);
    let touch = current_input_environment().interaction_mode() == InteractionMode::Touch;
    match (is_round, touch) {
        (true, true) => (side * 0.32).min(14.0),
        (true, false) => (side * 0.22).min(10.0),
        (false, true) => (side * 0.22).min(8.0),
        (false, false) => (side * 0.15).min(4.0),
    }
}

/// `color` under the light of a press.
pub(crate) fn lit(color: Color, glow: f32) -> Color {
    Color {
        a: color.a,
        ..Color::WHITE
            .with_opacity(light_strength() * glow)
            .blend_over(color.with_opacity(1.0))
    }
}

fn light_strength() -> f32 {
    match ColorPalette::current().scheme() {
        ColorScheme::Light => 0.42,
        ColorScheme::Dark => 0.16,
    }
}

/// Draw what is in `from` as if it were in `to`. Both sides change by the same
/// factor unless it wobbles, so that letters keep their shape.
pub(crate) fn paint_moved(
    ctx: &mut PaintContext<'_>,
    from: Rect,
    to: Rect,
    paint: impl FnOnce(&mut PaintContext<'_>),
) {
    let extra = Size::new(
        to.size.width - from.size.width,
        to.size.height - from.size.height,
    );
    let Some(map) = growing(from, extra).filter(|_| to != from) else {
        paint(ctx);
        return;
    };
    let mut content = PaintContext::new();
    paint(&mut content);
    ctx.draw_transformed(map, content.into_display_list());
}

/// The map that makes the longer side of `rect` larger by `extra` around the
/// middle, and the other one by the same factor.
fn growing(rect: Rect, extra: Size) -> Option<Affine> {
    let longest = rect.size.width.max(rect.size.height);
    (longest > 0.0).then(|| {
        Affine::scale_rotate(
            1.0 + extra.width / longest,
            1.0 + extra.height / longest,
            0.0,
            rect.center(),
        )
    })
}

/// What a whole view fills its bounds with, where the light of a press falls.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Face {
    pub corner_radius: f32,
    /// None if that is a picture or anything else of many colors.
    pub color: Option<Color>,
}

impl Face {
    /// Look for it in what was painted for a view of `size` at the origin.
    pub(crate) fn of(commands: &[PaintCommand], size: Size) -> Option<Self> {
        let near = |a: f32, b: f32| (a - b).abs() <= 1.0;
        commands.iter().find_map(|command| {
            let (rect, corner_radius, color) = match command {
                PaintCommand::FillRoundedRect {
                    rect,
                    corner_radius,
                    color,
                } => (*rect, *corner_radius, *color),
                PaintCommand::FillVerticalGradientRoundedRect {
                    rect,
                    corner_radius,
                    bottom_color,
                    ..
                } => (*rect, *corner_radius, *bottom_color),
                PaintCommand::FillPath { path, color } => {
                    let (rect, corner_radius) = rounded_rect(path)?;
                    (rect, corner_radius, *color)
                }
                _ => return None,
            };
            let fills = near(rect.left(), 0.0)
                && near(rect.top(), 0.0)
                && near(rect.right(), size.width)
                && near(rect.bottom(), size.height);
            (fills && color.a > 0.0).then_some(Self {
                corner_radius,
                color: Some(color),
            })
        })
    }

    /// How much light it takes. White cannot get any lighter: the light would
    /// only make the letters on it gray.
    fn opacity(&self) -> f32 {
        match self.color {
            None => 1.0,
            Some(color) if color.r.min(color.g).min(color.b) > 0.9 => 0.0,
            Some(color) => color.a,
        }
    }
}

/// The rounded rectangle, or the plain one, that a path draws.
fn rounded_rect(path: &[Point]) -> Option<(Rect, f32)> {
    let first = *path.first()?;
    let (mut left, mut top, mut right, mut bottom) = (first.x, first.y, first.x, first.y);
    let (mut area, mut before) = (0.0, *path.last()?);
    for point in path {
        left = left.min(point.x);
        top = top.min(point.y);
        right = right.max(point.x);
        bottom = bottom.max(point.y);
        area += (before.x * point.y - point.x * before.y) * 0.5;
        before = *point;
    }
    // Where its upper edge begins.
    let edge = (path.iter()).filter(|point| point.y - top < 0.01);
    let radius = edge.map(|point| point.x - left).fold(f32::MAX, f32::min);
    let rect = Rect::from_xywh(left, top, right - left, bottom - top);
    let expected =
        rect.size.width * rect.size.height - (4.0 - core::f32::consts::PI) * radius * radius;
    ((area.abs() - expected).abs() <= expected * 0.02).then_some((rect, radius))
}

/// How much a row of a list grows once it is lifted.
const ROW_GROWTH: f32 = 3.0;
/// The light of a press where nothing may move.
const STILL_LIGHT: f32 = 0.05;
const STILL_RADIUS: f32 = 4.0;

/// The press of a whole view, whatever is in it. It goes along with a view that
/// is carried away.
pub(crate) struct Held {
    press: Press,
    face: Option<Rc<Face>>,
    is_row: bool,
    is_still: bool,
}

impl Held {
    /// A press that begins now. `face` is None if the view has none.
    pub(crate) fn new(face: Option<Face>) -> Self {
        let mut held = Self {
            press: Press::default(),
            face: face.map(Rc::new),
            is_row: false,
            is_still: ReduceMotion::current(),
        };
        held.press.set(true);
        held
    }

    /// The same for a row of a list, which grows less and gets no light.
    pub(crate) fn row() -> Self {
        Self {
            is_row: true,
            ..Self::new(None)
        }
    }

    pub(crate) fn set(&mut self, pressed: bool) {
        self.press.set(pressed);
    }

    pub(crate) fn is_row(&self) -> bool {
        self.is_row
    }

    /// Nothing of it can be seen any more.
    pub(crate) fn is_over(&self) -> bool {
        self.press.0.is_none()
    }

    pub(crate) fn is_moving(&self) -> bool {
        self.press.is_moving()
    }

    pub(crate) fn advance(&mut self, elapsed: Duration) -> bool {
        self.press.advance(elapsed)
    }

    pub(crate) fn finish(&mut self) -> bool {
        self.press.finish()
    }

    pub(crate) fn swell(&self) -> Swell {
        let (width, height) = (self.press.0.as_ref()).map_or((0.0, 0.0), |motion| {
            (motion.width.value(), motion.height.value())
        });
        Swell {
            width,
            height,
            glow: if self.is_row { 0.0 } else { self.press.glow() },
            face: self.face.clone(),
            is_row: self.is_row,
            is_still: self.is_still,
        }
    }
}

/// How a whole view that is held looks in one frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Swell {
    /// 0 at rest and 1 while held.
    width: f32,
    height: f32,
    glow: f32,
    face: Option<Rc<Face>>,
    is_row: bool,
    is_still: bool,
}

impl Swell {
    pub(crate) fn without_light(self) -> Self {
        Self { glow: 0.0, ..self }
    }

    fn extra(&self, size: Size) -> Size {
        let growth = if self.is_row {
            ROW_GROWTH
        } else {
            button_growth(size, false)
        };
        Size::new(self.width * growth, self.height * growth)
    }

    /// The map for a view of `size`, or None while it has that size.
    pub(crate) fn transform(&self, size: Size) -> Option<Affine> {
        growing(Rect::new(Point::ZERO, size), self.extra(size))?.unless_identity()
    }

    /// How far the light reaches beyond the bounds of the view.
    pub(crate) fn outsets(&self, size: Size) -> EdgeInsets {
        let extra = self.extra(size);
        let side = |amount: f32| {
            if amount > 0.0 {
                amount * 0.5 + 1.0
            } else {
                0.0
            }
        };
        let (x, y) = (side(extra.width), side(extra.height));
        EdgeInsets::new(x, y, x, y)
    }

    /// Paint the light over a view of `size`.
    pub(crate) fn paint_light(&self, ctx: &mut PaintContext<'_>, origin: Point, size: Size) {
        let (color, radius) = if self.is_still {
            let color = ColorPalette::current().text_primary();
            let radius = (self.face.as_ref()).map_or(STILL_RADIUS, |face| face.corner_radius);
            (color.with_opacity(STILL_LIGHT * self.glow), radius)
        } else if let Some(face) = &self.face {
            // As that of a solid button.
            let opacity = light_strength() * 0.5 * self.glow * face.opacity();
            (Color::WHITE.with_opacity(opacity), face.corner_radius)
        } else {
            return;
        };
        if color.a <= 0.0 {
            return;
        }
        let Some(map) = self.transform(size) else {
            // In the same whole pixels as the view.
            ctx.fill_rounded_rect(Rect::new(origin, size), radius, color);
            return;
        };
        let mut light = PaintContext::new();
        light.fill_rounded_rect(Rect::new(Point::ZERO, size), radius, color);
        ctx.draw_transformed(map.placed_at(origin), light.into_display_list());
    }
}

fn inflated(rect: Rect, width: f32, height: f32) -> Rect {
    Rect::from_xywh(
        rect.origin.x - width * 0.5,
        rect.origin.y - height * 0.5,
        (rect.size.width + width).max(0.0),
        (rect.size.height + height).max(0.0),
    )
}

/// Where one of several items is along a bar: its middle and its length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Span {
    pub center: f32,
    pub length: f32,
}

impl Span {
    pub(crate) fn across(rect: Rect) -> Self {
        Self {
            center: rect.origin.x + rect.size.width * 0.5,
            length: rect.size.width,
        }
    }

    pub(crate) fn along(rect: Rect) -> Self {
        Self {
            center: rect.origin.y + rect.size.height * 0.5,
            length: rect.size.height,
        }
    }

    fn values(self) -> [f32; 2] {
        [self.center, self.length]
    }
}

/// How the mark of the selected item looks while it is not at rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Mark {
    pub span: Span,
    /// 0 for the plain mark and 1 for the lens that it becomes when held.
    pub lift: f32,
    /// How much of the color of the lens it has. This goes later than the shape,
    /// so that the drop melts into the plain mark.
    pub tone: f32,
    /// How far it is drawn out along its way, or squashed if this is negative.
    pub stretch: f32,
}

impl Mark {
    /// Length and thickness when those would be `length` and `thickness`.
    pub(crate) fn stretched(&self, length: f32, thickness: f32) -> Size {
        Size::new(
            (length * (1.0 + 0.5 * self.stretch)).max(0.0),
            (thickness * (1.0 - 0.3 * self.stretch)).max(0.0),
        )
    }

    pub(crate) fn opacity(&self) -> f32 {
        self.lift.clamp(0.0, 1.0)
    }
}

/// The mark of the selected item in a bar. It can be picked up, and is then
/// exactly where the finger or pointer is.
///
/// It slides to the next item, but no farther: whoever chose something looks
/// at that already, and would only wait for the mark to arrive.
#[derive(Default)]
pub(crate) struct Slide(Option<Box<SlideMotion>>);

struct SlideMotion {
    span: Animated<[f32; 2]>,
    lift: Animated<f32>,
    tone: Animated<f32>,
    stretch: f32,
    stretch_speed: f32,
    held: bool,
    /// Whether this shows. A press begins to do so with the next frame.
    is_shown: bool,
    /// The selection changed, and no frame has passed since.
    is_fresh: bool,
    /// Where the press began, until it has moved enough to be a drag.
    pressed_at: Option<f32>,
    /// The press turned out to be none, and need not be shown any longer.
    is_dropped: bool,
    dragged: Option<Dragged>,
    /// The middle in the last frame, for the speed.
    last_center: f32,
    shown: Duration,
}

struct Dragged {
    target: Span,
    /// How far from the target it was picked up. This is soon made up for.
    offset: f32,
}

const SLIDE: Duration = ms(260);
/// How the color of a lens goes after it was let go.
const MELT: Animation = Animation::ease_in_out(ms(460));
/// The farthest that it slides, in lengths of an item.
const NEAR: f32 = 1.3;
/// It is a little squashed when it appears somewhere else.
const ARRIVAL: f32 = -0.22;
/// A press that moves less than this stays on its item.
const DRAG_DISTANCE: f32 = 4.0;

impl SlideMotion {
    fn at(span: Span) -> Box<Self> {
        Box::new(Self {
            span: Animated::new(span.values()),
            lift: Animated::new(0.0),
            tone: Animated::new(0.0),
            stretch: 0.0,
            stretch_speed: 0.0,
            held: false,
            is_shown: false,
            is_fresh: false,
            pressed_at: None,
            is_dropped: false,
            dragged: None,
            last_center: span.center,
            shown: Duration::ZERO,
        })
    }

    fn center(&self) -> f32 {
        self.span.value()[0]
    }

    fn put(&mut self, span: Span) {
        self.span = Animated::new(span.values());
        self.last_center = span.center;
    }

    /// Begin to turn into a lens.
    fn lift(&mut self) {
        self.shown = Duration::ZERO;
        self.is_dropped = false;
        self.lift
            .retarget(1.0, Some(Animation::spring(ms(280), 0.72)));
        self.tone.retarget(1.0, Some(Animation::ease_out(ms(160))));
    }

    /// Slide to an item, or be there at once if that is far away.
    fn go_to(&mut self, item: Span) {
        if (self.center() - item.center).abs() > item.length * NEAR {
            self.put(item);
            self.stretch = ARRIVAL;
        } else {
            self.span
                .retarget(item.values(), Some(Animation::spring(SLIDE, 0.9)));
        }
    }

    fn follow(&mut self, elapsed: f32) {
        let Some(dragged) = &mut self.dragged else {
            return;
        };
        let rest = libm::expf(-elapsed / 0.035);
        dragged.offset *= rest;
        let target = dragged.target;
        let mut length = target.length + (self.span.value()[1] - target.length) * rest;
        if dragged.offset.abs() < 0.1 && (length - target.length).abs() < 0.1 {
            dragged.offset = 0.0;
            length = target.length;
        }
        self.span = Animated::new([target.center + dragged.offset, length]);
    }

    fn is_moving(&self) -> bool {
        let is_behind = (self.dragged.as_ref())
            .is_some_and(|dragged| dragged.target.values() != self.span.value());
        is_behind
            || self.center() != self.last_center
            || self.span.is_active()
            || self.lift.is_active()
            || self.tone.is_active()
            || self.stretch != 0.0
            || self.stretch_speed != 0.0
            || !self.held
    }

    /// Follow the speed along the bar with a soft spring, which goes on a
    /// little when the mark stops.
    fn wobble(&mut self, speed: f32, elapsed: f32) {
        const STIFFNESS: f32 = 420.0;
        const DAMPING: f32 = 16.0;
        const PARTS: usize = 4;
        let target = (speed.abs() / 2400.0).min(0.4);
        let step = elapsed / PARTS as f32;
        for _ in 0..PARTS {
            let pull = (target - self.stretch) * STIFFNESS - self.stretch_speed * DAMPING;
            self.stretch_speed += pull * step;
            self.stretch += self.stretch_speed * step;
        }
        if target < 0.004 && self.stretch.abs() < 0.004 && self.stretch_speed.abs() < 0.1 {
            self.stretch = 0.0;
            self.stretch_speed = 0.0;
        }
    }
}

/// Whether the mark is at the selected item at all times.
fn rests() -> bool {
    current_transaction().disables_animations || ReduceMotion::current()
}

impl Slide {
    /// The selection changed from the item at `from` to the one at `to`.
    pub(crate) fn start(&mut self, from: Span, to: Span) {
        if rests() {
            self.0 = None;
        } else {
            // At once, or the mark would be seen in its new place first.
            let motion = self.0.get_or_insert_with(|| SlideMotion::at(from));
            if !motion.held {
                motion.go_to(to);
            }
            motion.is_shown = true;
            motion.is_fresh = true;
        }
    }

    /// Pick up the mark, which rests at `home`, at the item that was pressed.
    /// `at` is where along the bar.
    pub(crate) fn press(&mut self, home: Span, item: Span, at: f32) {
        if rests() {
            return;
        }
        let motion = self.0.get_or_insert_with(|| SlideMotion::at(home));
        motion.held = true;
        motion.dragged = None;
        // The answer to a press is where that is, however far from home.
        motion.put(item);
        motion.pressed_at = Some(at);
        motion.lift();
    }

    /// Lift the mark at the item that was pressed. It goes there from `home` if
    /// that is near. `at` is where along the bar.
    pub(crate) fn press_from(&mut self, home: Span, item: Span, at: f32) {
        if rests() {
            return;
        }
        let from = self.0.as_ref().map_or(home, |motion| {
            let [center, length] = motion.span.value();
            Span { center, length }
        });
        self.press(home, item, at);
        if let Some(motion) = &mut self.0
            && from != item
        {
            motion.put(from);
            motion.go_to(item);
        }
    }

    /// Be a lens until the mark has arrived, if it is on its way.
    pub(crate) fn lift_on_the_way(&mut self, to: Span) {
        if let Some(motion) = &mut self.0
            && !motion.held
            && (motion.center() - to.center).abs() > 1.0
        {
            motion.lift();
        }
    }

    /// Let the mark follow a pointer at `target`, which has the length of the
    /// item there.
    pub(crate) fn drag(&mut self, target: Span, at: f32) {
        let Some(motion) = self.0.as_mut().filter(|motion| motion.held) else {
            return;
        };
        if let Some(start) = motion.pressed_at {
            if (at - start).abs() < DRAG_DISTANCE {
                return;
            }
            motion.pressed_at = None;
        }
        let [center, length] = motion.span.value();
        let offset =
            (motion.dragged.as_ref()).map_or(center - target.center, |dragged| dragged.offset);
        motion.dragged = Some(Dragged { target, offset });
        // At once, as this is what the finger pushes.
        motion.span = Animated::new([target.center + offset, length]);
    }

    /// Be at an item at once, and squashed as if it had just arrived. One that
    /// is held goes on from there.
    pub(crate) fn appear(&mut self, item: Span) {
        if rests() {
            self.0 = None;
            return;
        }
        let motion = self.0.get_or_insert_with(|| SlideMotion::at(item));
        motion.put(item);
        motion.stretch = ARRIVAL;
        motion.pressed_at = None;
        motion.dragged = None;
        motion.is_shown = true;
        motion.is_fresh = true;
    }

    /// Forget a press that has become something else, such as scrolling. Unlike
    /// one that was meant, it need not be seen.
    pub(crate) fn drop_press(&mut self) {
        if let Some(motion) = &mut self.0 {
            motion.is_dropped = true;
        }
        self.release();
    }

    /// Let the mark go to where the selection is.
    pub(crate) fn release(&mut self) {
        if let Some(motion) = &mut self.0 {
            motion.held = false;
            motion.dragged = None;
        }
    }

    pub(crate) fn is_held(&self) -> bool {
        self.0.as_ref().is_some_and(|motion| motion.held)
    }

    pub(crate) fn is_moving(&self) -> bool {
        self.0.as_ref().is_some_and(|motion| motion.is_moving())
    }

    /// Return whether anything looks different. `home` is where the selected
    /// item is now, which can change on the way.
    pub(crate) fn advance(&mut self, mut elapsed: Duration, home: Span) -> bool {
        // Building the newly selected page can take longer than the whole way.
        if let Some(motion) = &mut self.0
            && core::mem::take(&mut motion.is_fresh)
        {
            elapsed = elapsed.min(LONGEST_STEP);
        }
        in_steps(elapsed, |step| self.step(step, home))
    }

    fn step(&mut self, elapsed: Duration, home: Span) -> bool {
        let Some(motion) = &mut self.0 else {
            return false;
        };
        if !motion.is_moving() {
            return false;
        }
        motion.is_shown = true;
        motion.shown = motion.shown.saturating_add(elapsed);
        if !motion.held {
            motion.go_to(home);
            // It stays a lens until it is nearly there.
            if (motion.is_dropped || motion.shown >= SHORTEST_PRESS)
                && (motion.center() - home.center).abs() < home.length * 0.4
            {
                motion
                    .lift
                    .retarget(0.0, Some(Animation::spring(ms(320), 0.75)));
                motion.tone.retarget(0.0, Some(MELT));
            }
        }
        // What was put somewhere else did not travel there.
        let before = motion.last_center;
        let seconds = elapsed.as_secs_f32();
        motion.follow(seconds);
        motion.span.advance(elapsed);
        motion.lift.advance(elapsed);
        motion.tone.advance(elapsed);
        motion.last_center = motion.center();
        let speed = (motion.last_center - before) / seconds;
        motion.wobble(speed, seconds);
        let rests = !motion.held
            && !motion.span.is_active()
            && !motion.lift.is_active()
            && !motion.tone.is_active()
            && *motion.lift.target() == 0.0
            && motion.stretch == 0.0;
        if rests {
            self.0 = None;
        }
        true
    }

    pub(crate) fn finish(&mut self) -> bool {
        self.0.take().is_some()
    }

    /// What to draw instead of the resting mark.
    pub(crate) fn mark(&self) -> Option<Mark> {
        let motion = self.0.as_ref().filter(|motion| motion.is_shown)?;
        let [center, length] = motion.span.value();
        Some(Mark {
            span: Span { center, length },
            lift: motion.lift.value(),
            tone: motion.tone.value(),
            stretch: motion.stretch,
        })
    }
}

/// Whether a label is all inside a mark, and must not be drawn below it as
/// well: two copies look bold. The resting pill is a little smaller than its
/// item.
pub(crate) fn covers(mark: Span, item: Span) -> bool {
    const MARGIN: f32 = 8.0;
    (mark.center - item.center).abs() <= (mark.length - item.length) * 0.5 + MARGIN
}

/// How far the shadows of a lens go beyond it, of any strength: a weak one is
/// blurred as far as a strong one, but does not lie as far below.
pub(crate) const LENS_SHADOW: EdgeInsets = EdgeInsets {
    left: 14.0,
    top: 14.0,
    right: 14.0,
    bottom: 20.0,
};

/// What is below the labels in a lens that is `opacity` of the way there, and
/// has `tone` of its color: its shadow, which is `height` of that of a lens
/// that stands high, and the `bar` with the `mark` of the selection, so that
/// the labels that the bar has there do not show twice.
pub(crate) fn paint_lens_body(
    ctx: &mut PaintContext<'_>,
    (rect, radius): (Rect, f32),
    (opacity, tone, height): (f32, f32, f32),
    mark: Color,
    (bar, bar_radius, bar_color): (Rect, f32, Color),
) {
    let palette = ColorPalette::current();
    let primary = palette.primary();
    let is_drop = crate::glass::glass_lens() == GlassLens::Drop;
    paint_lens_shadow(ctx, (rect, radius), opacity, height, primary);
    let body = opacity.max(tone);
    if body > 0.0 {
        ctx.push_rounded_clip(bar, bar_radius);
        ctx.fill_rounded_rect(rect, radius, bar_color.with_opacity(body));
        ctx.pop_clip();
        if !is_drop && palette.scheme() == ColorScheme::Light {
            ctx.fill_rounded_rect(rect, radius, Color::WHITE.with_opacity(0.5 * body));
        }
    }
    // The color of the resting mark stays, and only gets denser.
    ctx.fill_rounded_rect(rect, radius, mark);
    if is_drop && tone > 0.0 {
        // The glass goes with the shape, and takes the shade in it along.
        let gone = (tone - opacity).max(0.0);
        let shade = 0.05 * gone * gone;
        ctx.fill_rounded_rect(rect, radius, primary.with_opacity(0.16 * tone + shade));
    }
}

/// How dense the light is that goes through a drop into its shadow.
const LIGHT: f32 = 0.30;

/// The shadow of a lens that is `opacity` of the way there, with `height` of
/// that of one that stands high. Light goes through a drop of the color `gel`.
fn paint_lens_shadow(
    ctx: &mut PaintContext<'_>,
    (rect, radius): (Rect, f32),
    opacity: f32,
    height: f32,
    gel: Color,
) {
    if opacity <= 0.0 {
        return;
    }
    let palette = ColorPalette::current();
    let mut shadow = |color: Color, alpha: f32, blur: f32, down: f32| {
        let offset = Offset::new(0.0, down * opacity * height);
        let color = color.with_opacity(alpha * opacity * height);
        ctx.draw_rounded_rect_shadow(rect, radius, offset, blur, 0.0, color);
    };
    shadow(palette.shadow(), 0.06, 14.0, 6.0);
    if crate::glass::glass_lens() == GlassLens::Drop {
        shadow(palette.shadow(), 0.03, 4.0, 3.0);
        shadow(gel, LIGHT, 10.0, 4.0);
    }
}

/// What is below a lens that knows nothing of what it is over, so that its
/// labels are painted only once. Its shadow then shows through it, and counts
/// as part of the color that it has.
pub(crate) fn paint_clear_lens_body(
    ctx: &mut PaintContext<'_>,
    shape: (Rect, f32),
    (opacity, tone, height): (f32, f32, f32),
    mark: Color,
    gel: Color,
) {
    paint_lens_shadow(ctx, shape, opacity, height, gel);
    ctx.fill_rounded_rect(shape.0, shape.1, mark);
    let is_drop = crate::glass::glass_lens() == GlassLens::Drop;
    if is_drop && tone > 0.0 {
        let wash = (0.28 - LIGHT * opacity * height).clamp(0.0, 0.16);
        ctx.fill_rounded_rect(shape.0, shape.1, gel.with_opacity(wash * tone));
    }
}

/// The color of a label in a lens. It stands out from the denser gel too.
pub(crate) fn lens_label(color: Color, tone: f32) -> Color {
    let palette = ColorPalette::current();
    let share = match palette.scheme() {
        ColorScheme::Light => 0.2,
        ColorScheme::Dark => 0.45,
    };
    color.interpolate(&palette.text(), share * tone)
}

/// How much larger things look through a lens.
pub(crate) fn lens_scale(lift: f32) -> f32 {
    1.0 + 0.06 * lift
}

/// Whether a lens that is `opacity` of the way there has glass to see.
pub(crate) fn shows_lens(opacity: f32) -> bool {
    opacity > 0.04 && glass_quality() == GlassQuality::Refractive
}

/// The glass of a lens that is `opacity` of the way there, over all that shows
/// in it. `reads_backdrop` must be true for whoever draws this.
pub(crate) fn paint_lens(ctx: &mut PaintContext<'_>, (rect, radius): (Rect, f32), opacity: f32) {
    if shows_lens(opacity) {
        ctx.glass_lens_rounded_rect(rect, radius, crate::glass::glass_lens(), opacity);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = ms(16);
    const HOME: Span = Span {
        center: 50.0,
        length: 80.0,
    };
    const OTHER: Span = Span {
        center: 210.0,
        length: 80.0,
    };

    #[test]
    fn a_press_grows_overshoots_back_and_leaves_nothing() {
        let rect = Rect::from_xywh(10.0, 10.0, 40.0, 40.0);
        let mut press = Press::default();
        assert!(!press.is_moving());
        assert_eq!(press.grown(rect, 10.0), rect);
        press.set(true);
        assert_eq!(press.glow(), 1.0, "the light comes at once");
        for _ in 0..40 {
            press.advance(FRAME);
        }
        assert!(!press.is_moving(), "a held control needs no frames");
        assert_eq!(press.grown(rect, 10.0).size, Size::new(50.0, 50.0));

        press.set(false);
        assert!(press.is_moving());
        let (mut smallest, mut out_of_phase) = (f32::MAX, 0.0f32);
        let mut frames = 0;
        while press.is_moving() {
            press.advance(FRAME);
            let size = press.grown(rect, 10.0).size;
            smallest = smallest.min(size.width);
            out_of_phase = out_of_phase.max((size.width - size.height).abs());
            frames += 1;
            assert!(frames < 60, "it settles");
        }
        assert!(smallest < 39.0 && smallest > 35.0, "{smallest}");
        assert!(out_of_phase > 0.5, "{out_of_phase}");
        assert!(press.0.is_none());
        assert_eq!(press.grown(rect, 10.0), rect);
    }

    #[test]
    fn a_tap_shorter_than_a_frame_is_seen() {
        let rect = Rect::from_xywh(0.0, 0.0, 40.0, 40.0);
        let mut press = Press::default();
        press.set(true);
        press.set(false);
        let mut largest = 0.0f32;
        while press.is_moving() {
            press.advance(FRAME);
            largest = largest.max(press.grown(rect, 10.0).size.width);
        }
        assert!(largest > 44.0, "{largest}");
    }

    #[test]
    fn without_animation_nothing_moves() {
        crate::animation::without_animation(|| {
            let mut press = Press::default();
            press.set(true);
            assert!(!press.is_moving());
            let mut slide = Slide::default();
            slide.press(HOME, OTHER, 210.0);
            slide.start(HOME, OTHER);
            assert!(!slide.is_moving());
        });
    }

    #[test]
    fn a_mark_appears_where_it_is_pressed_and_never_travels_far() {
        const NEXT: Span = Span {
            center: 130.0,
            length: 80.0,
        };
        let mut slide = Slide::default();
        slide.press(HOME, OTHER, 210.0);
        slide.advance(FRAME, HOME);
        assert_eq!(slide.mark().unwrap().span, OTHER);
        slide.release();
        slide.advance(FRAME, HOME);
        assert_eq!(slide.mark().unwrap().span, HOME, "nor back");

        let mut slide = Slide::default();
        slide.start(HOME, OTHER);
        assert_eq!(slide.mark().unwrap().span, OTHER);
        assert!(slide.is_moving(), "but it is seen to arrive");

        let mut slide = Slide::default();
        slide.start(HOME, NEXT);
        assert_eq!(slide.mark().unwrap().span, HOME);
        let mut frames = 0;
        while slide.is_moving() {
            slide.advance(FRAME, NEXT);
            let center = slide.mark().map_or(NEXT.center, |mark| mark.span.center);
            assert!(center <= NEXT.center + 2.0, "{center}");
            frames += 1;
        }
        assert!(frames < 50, "{frames}");
    }

    #[test]
    fn a_dragged_mark_is_where_the_finger_is() {
        let mut slide = Slide::default();
        slide.press(HOME, HOME, 70.0);
        slide.drag(HOME, 80.0);
        for _ in 0..30 {
            slide.advance(FRAME, HOME);
        }
        for step in 1..20 {
            let center = 50.0 + step as f32 * 8.0;
            slide.drag(Span { center, ..HOME }, center);
            assert_eq!(slide.mark().unwrap().span.center, center, "before a frame");
            slide.advance(FRAME, HOME);
            assert_eq!(slide.mark().unwrap().span.center, center);
        }
    }

    #[test]
    fn a_mark_follows_stretches_and_settles_where_the_selection_is() {
        let mut slide = Slide::default();
        slide.press(HOME, HOME, 50.0);
        slide.drag(OTHER, 52.0);
        slide.advance(FRAME, HOME);
        assert_eq!(slide.mark().unwrap().span, HOME, "too little for a drag");
        slide.drag(OTHER, 210.0);
        let mut stretch = 0.0f32;
        let mut squash = 0.0f32;
        for _ in 0..80 {
            slide.advance(FRAME, HOME);
            let mark = slide.mark().unwrap();
            stretch = stretch.max(mark.stretch);
            squash = squash.min(mark.stretch);
        }
        assert!(stretch > 0.1, "{stretch}");
        assert!(squash < -0.02, "{squash}");
        let mark = slide.mark().unwrap();
        assert_eq!((mark.span, mark.lift), (OTHER, 1.0));
        assert!(!slide.is_moving(), "a finger that rests needs no frames");

        slide.release();
        let mut frames = 0;
        while slide.is_moving() {
            slide.advance(FRAME, HOME);
            frames += 1;
            assert!(frames < 100, "it settles");
        }
        assert!(slide.mark().is_none());
    }
}

#[cfg(test)]
#[path = "reaction_tests.rs"]
mod in_a_window;

#[cfg(test)]
#[path = "mark_commands_tests.rs"]
mod commands;
