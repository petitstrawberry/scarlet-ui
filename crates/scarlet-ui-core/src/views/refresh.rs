//! Loading the newest items by pulling a scrolling view beyond its top.

use super::controls::spinner::{SPOKES, paint_spokes, step};
use super::list::AnyView;
use super::motion;
use crate::accessibility::{
    AccessibilityInfo, AccessibilityPart, AccessibilityProperties, AccessibilityRole,
};
use crate::animation::{AnimatedValue, Animation};
use crate::color::ColorPalette;
use crate::element::{
    Element, RenderObject, LayoutConstraints, RenderElement, ScrollOffsetUpdate,
    UpdateResult,
};
use crate::environment::{EnvironmentKey, IsEnabled};
use crate::event::{
    Event, GesturePhase, MouseEvent, Phase, ScrollSource, TouchGesture, WheelPhase,
};
use crate::geometry::{Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::state::{Binding, Listenable, State};
use crate::view::View;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec;
use alloc::vec::Vec;
use core::any::Any;
use core::cell::{Cell, RefCell};
use core::time::Duration;

/// Room for the spinner while the work lasts.
const ROOM: f32 = 48.0;
/// How far the content has to be pulled, and how much of the way it follows.
const REACH: f32 = 60.0;
const FOLLOWS: f32 = 0.5;
const SPINNER: f32 = 20.0;
const SETTLE: Animation = Animation::ease_out(Duration::from_millis(200));

/// Whether the work goes on, and what begins it.
#[derive(Clone)]
pub(super) struct Refresh {
    refreshing: State<bool>,
    action: Rc<dyn Fn()>,
}

impl Refresh {
    pub fn new(refreshing: impl Into<Binding<bool>>, action: impl Fn() + 'static) -> Self {
        Self {
            refreshing: refreshing.into().into_state(),
            action: Rc::new(action),
        }
    }

    /// Put something around a scrolling view that tells `scrolled` its position.
    pub fn around<V: View>(&self, content: V, scrolled: Scrolled) -> Refreshable<V> {
        Refreshable {
            content,
            refresh: self.clone(),
            scrolled,
        }
    }
}

/// Where a scrolling view tells the one around it how far it is scrolled. Copies
/// of the two can be mounted in several places, so this only hands the record of
/// each place on, while its views are described.
#[derive(Clone, Default)]
pub(super) struct Scrolled(Rc<RefCell<Rc<Cell<f32>>>>);

impl Scrolled {
    /// The record for the views that are being described.
    pub fn record(&self) -> Rc<Cell<f32>> {
        self.0.borrow().clone()
    }

    pub fn is_same_as(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// Build a scrolling view that can be pulled if there is something to refresh.
pub(super) fn around(
    refresh: Option<&Refresh>,
    build: impl FnOnce(Option<Scrolled>) -> Box<dyn View>,
) -> Box<dyn View> {
    let Some(refresh) = refresh else {
        return build(None);
    };
    let scrolled = Scrolled::default();
    let content = AnyView::new(build(Some(scrolled.clone())));
    Box::new(refresh.around(content, scrolled))
}

/// A scrolling view that is pulled down to refresh what it shows. See
/// [`ScrollView::refreshable`](crate::views::ScrollView::refreshable).
#[derive(Clone)]
pub struct Refreshable<V: View> {
    content: V,
    refresh: Refresh,
    scrolled: Scrolled,
}

impl<V: View + Clone> View for Refreshable<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| {
                let refreshing = view.refresh.refreshing.get();
                let scrolled = Rc::default();
                view.scrolled.0.replace(Rc::clone(&scrolled));
                RefreshRenderObject {
                    refresh: view.refresh.clone(),
                    scrolled,
                    enabled: IsEnabled::current(),
                    refreshing,
                    shift: AnimatedValue::new(if refreshing { ROOM } else { 0.0 }),
                    pull: None,
                    wheel_from_top: None,
                    elapsed: Duration::ZERO,
                    needs_layout: false,
                    size: Size::ZERO,
                }
            },
            |object, view| {
                view.scrolled.0.replace(object.scrolled.clone());
                object.refresh = view.refresh.clone();
                object.enabled = IsEnabled::current();
                if !object.enabled {
                    object.let_go();
                }
                if !object.follow_state() {
                    return UpdateResult::NoChange;
                }
                object.needs_layout = true;
                UpdateResult::Updated
            },
            |view| &view.content,
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.refresh.refreshing]
    }

    fn content_consumes_safe_area(&self) -> bool {
        self.content.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Puller {
    Finger(u64),
    Trackpad,
}

#[derive(Clone, Copy)]
struct Pull {
    by: Puller,
    /// How far the finger is below the place where the content began to follow.
    distance: f32,
    /// One pull begins the work once.
    is_done: bool,
}

struct RefreshRenderObject {
    refresh: Refresh,
    /// How far the content is scrolled.
    scrolled: Rc<Cell<f32>>,
    enabled: bool,
    refreshing: bool,
    /// How far the content is below its place.
    shift: AnimatedValue<f32>,
    pull: Option<Pull>,
    /// Whether the gesture of the trackpad began at the top. The movement that
    /// remains after a flick from further down does not pull.
    wheel_from_top: Option<bool>,
    elapsed: Duration,
    needs_layout: bool,
    size: Size,
}

impl RefreshRenderObject {
    /// Where the content rests.
    fn rest(&self) -> f32 {
        if self.refreshing { ROOM } else { 0.0 }
    }

    /// Return whether the work has begun or ended.
    fn follow_state(&mut self) -> bool {
        let refreshing = self.refresh.refreshing.get();
        if core::mem::replace(&mut self.refreshing, refreshing) == refreshing {
            return false;
        }
        if refreshing {
            self.elapsed = Duration::ZERO;
        }
        if self.pull.is_none() {
            let rest = self.rest();
            motion::move_to(&mut self.shift, rest, Some(SETTLE));
        }
        true
    }

    /// Whether a movement by this would pull the content.
    fn can_pull(&self, x: f32, y: f32) -> bool {
        self.enabled && self.scrolled.get() <= 0.0 && y > 0.0 && y > x.abs()
    }

    /// Follow a movement. Return whether it was used up.
    fn follow(&mut self, by: Puller, y: f32) -> bool {
        let start = self.shift.value() / FOLLOWS;
        let pull = self.pull.get_or_insert(Pull {
            by,
            distance: start,
            is_done: self.refreshing,
        });
        if pull.by != by {
            return false;
        }
        pull.distance += y;
        // While there is room for the spinner, the rest is for scrolling.
        let least = if self.refreshing { ROOM } else { 0.0 };
        let mut shift = pull.distance * FOLLOWS;
        if shift <= least {
            self.pull = None;
            self.shift = AnimatedValue::new(least);
            return false;
        }
        if shift > REACH {
            shift = REACH + (shift - REACH) * 0.25;
            shift = shift.min(self.size.height / 2.0);
        }
        self.shift = AnimatedValue::new(shift);
        if shift >= REACH && !pull.is_done {
            pull.is_done = true;
            self.refresh.refreshing.set(true);
            (self.refresh.action)();
        }
        true
    }

    fn release(&mut self, by: Puller) -> bool {
        self.pull.is_some_and(|pull| pull.by == by) && self.let_go()
    }

    /// End a pull, whoever it is from. Return whether there was one.
    fn let_go(&mut self) -> bool {
        let pulled = self.pull.take().is_some();
        if pulled {
            let rest = self.rest();
            motion::move_to(&mut self.shift, rest, Some(SETTLE));
        }
        pulled
    }

    fn handle_wheel(&mut self, event: &MouseEvent) -> bool {
        let MouseEvent::Wheel {
            delta_x,
            delta_y,
            phase,
            source: ScrollSource::Trackpad,
            ..
        } = event
        else {
            return false;
        };
        if matches!(phase, WheelPhase::Ended | WheelPhase::Cancelled) {
            self.wheel_from_top = None;
            self.release(Puller::Trackpad);
            // The scrolling view has to know as well.
            return false;
        }
        let (x, y) = (*delta_x, *delta_y);
        let is_at_top = self.scrolled.get() <= 0.0;
        if *phase == WheelPhase::Started {
            self.wheel_from_top = None;
        }
        let from_top = *self.wheel_from_top.get_or_insert(is_at_top);
        let pulls = self.pull.is_some_and(|pull| pull.by == Puller::Trackpad);
        (pulls || (from_top && self.can_pull(x, y))) && self.follow(Puller::Trackpad, y)
    }

    fn place(&self, children: &mut [Box<dyn Element>]) -> bool {
        let place = Point::new(0.0, libm::roundf(self.shift.value()));
        (children.first_mut()).is_some_and(|child| {
            let moves = child.position() != place;
            child.set_position(place);
            moves
        })
    }

    fn spinner(&self) -> Rect {
        let y = self.shift.value().min(ROOM) / 2.0 - SPINNER / 2.0;
        Rect::from_xywh((self.size.width - SPINNER) / 2.0, y, SPINNER, SPINNER)
    }
}

impl RenderObject for RefreshRenderObject {
    fn fill_width(&self) -> bool {
        true
    }

    fn fill_height(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = constraints.constrain(Size::ZERO);
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        self.needs_layout = false;
        // Everything can be reached while there is less room.
        let room = self.rest().min(constraints.max_height);
        self.size = (children.first_mut()).map_or(Size::ZERO, |child| {
            let size = child.layout(LayoutConstraints {
                min_height: (constraints.min_height - room).max(0.0),
                max_height: (constraints.max_height - room).max(0.0),
                ..constraints
            });
            Size::new(size.width, size.height + room)
        });
        self.place(children);
        self.size
    }

    fn apply_scroll_offset(&mut self, children: &mut [Box<dyn Element>]) -> ScrollOffsetUpdate {
        self.place(children);
        ScrollOffsetUpdate::NeedsPaint
    }

    fn apply_view_scroll_offset(
        &mut self,
        children: &mut [Box<dyn Element>],
    ) -> ScrollOffsetUpdate {
        if self.place(children) {
            ScrollOffsetUpdate::NeedsPaint
        } else {
            ScrollOffsetUpdate::None
        }
    }

    fn update_needs_layout(&self) -> bool {
        self.needs_layout
    }

    fn update_needs_subtree_paint(&self) -> bool {
        false
    }

    fn owns_view_state(&self) -> bool {
        true
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, point: Point) -> bool {
        Rect::new(Point::ZERO, self.size).contains(point)
    }

    fn clip_bounds(&self, origin: Point) -> Option<(Rect, f32)> {
        (self.shift.value() != 0.0).then(|| (Rect::new(origin, self.size), 0.0))
    }

    fn accepts_touch_scroll(&self) -> bool {
        self.enabled
    }

    fn captures_wheel_event(&self, event: &MouseEvent) -> bool {
        matches!(event, MouseEvent::Wheel { delta_x, delta_y, .. }
            if self.can_pull(*delta_x, *delta_y))
    }

    fn handle_event(&mut self, event: &Event, phase: Phase) -> bool {
        if !self.enabled {
            return false;
        }
        match event {
            Event::TouchGesture(TouchGesture::Scroll {
                id,
                phase: step,
                delta_x,
                delta_y,
            }) => {
                let by = Puller::Finger(*id);
                if matches!(step, GesturePhase::Ended | GesturePhase::Cancelled) {
                    return phase != Phase::Capture && self.release(by);
                }
                let (x, y) = (*delta_x, *delta_y);
                // While it pulls, it goes before what is in it, so that the content
                // is back in its place before it scrolls. Otherwise after it.
                let pulls = self.pull.is_some_and(|pull| pull.by == by);
                let begins =
                    || phase != Phase::Capture && self.pull.is_none() && self.can_pull(x, y);
                (pulls || begins()) && self.follow(by, y)
            }
            Event::Mouse(wheel @ MouseEvent::Wheel { .. }) if phase != Phase::Bubble => {
                self.handle_wheel(wheel)
            }
            _ => false,
        }
    }

    fn has_visual_animation(&self) -> bool {
        self.shift.is_active() || self.refreshing
    }

    fn advance_visual_animation(&mut self, elapsed: Duration) -> bool {
        let moved = motion::advance(&mut self.shift, Some(elapsed));
        if !self.refreshing {
            return moved;
        }
        let before = step(self.elapsed);
        self.elapsed += elapsed;
        step(self.elapsed) != before || moved
    }

    fn finish_visual_animation(&mut self) -> bool {
        motion::advance(&mut self.shift, None)
    }

    fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) -> bool {
        let shift = self.shift.value();
        if shift <= 0.0 {
            return false;
        }
        let spinner = self.spinner();
        let spinner = Rect::new(
            Point::new(origin.x + spinner.left(), origin.y + spinner.top()),
            spinner.size,
        );
        let color = ColorPalette::current().text_primary();
        ctx.push_clip(Rect::from_xywh(origin.x, origin.y, self.size.width, shift));
        if self.refreshing || self.pull.is_none() {
            let strength = (shift / ROOM).min(1.0);
            let first = step(self.elapsed);
            paint_spokes(ctx, spinner, color.with_opacity(strength), first, SPOKES);
        } else {
            // One spoke after the other, until it begins to turn.
            let count = (shift / REACH * SPOKES as f32) as u32;
            let last = count.saturating_sub(1);
            paint_spokes(ctx, spinner, color, last, count.min(SPOKES));
        }
        ctx.pop_clip();
        true
    }

    fn accessibility(&self) -> Option<AccessibilityInfo> {
        self.refreshing.then(|| {
            let wheel = AccessibilityProperties::new(AccessibilityRole::ProgressIndicator);
            let part = AccessibilityPart::new(1, self.spinner(), wheel);
            AccessibilityInfo::default().parts(vec![part])
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn render(&mut self) {}
}

#[cfg(test)]
#[path = "refresh_tests.rs"]
mod tests;
