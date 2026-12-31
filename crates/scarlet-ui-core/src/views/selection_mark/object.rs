//! What draws and moves the mark, and what stands for one item.

use super::MarkStyle;
use super::core::{Look, MarkCore, Place, Shape, shifted, union};
use crate::accessibility::{
    AccessibilityAction, AccessibilityActions, AccessibilityInfo, AccessibilityProperties,
    AccessibilityRole,
};
use crate::element::{Element, ElementRenderObject, LayoutConstraints, UpdateResult};
use crate::event::{
    DragEvent, DragGesture, Event, GestureInput, GesturePhase, GestureSpec, KeyCode, KeyEvent,
    MouseButton, MouseEvent, Phase, TouchDragAxis, TouchGesture, TouchPhase,
};
use crate::geometry::{EdgeInsets, Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::views::style;
use ::core::any::Any;
use ::core::cell::Cell;
use ::core::time::Duration;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec::Vec;

/// One item, for assistive technology.
pub(super) trait Choice {
    fn is_chosen(&self) -> bool;
    fn choose(&self);
}

/// The items of a mark, whatever the type of their values is.
pub(super) trait Choices {
    /// Use another `Binding` for the selection.
    fn follow(&mut self, selection: &dyn Any);
    /// Take the present items and put where they are into `taken`. If they are
    /// others than before, return where each of the old ones is now.
    fn take(&mut self, places: &dyn Any, taken: &mut Vec<Place>) -> Option<Vec<Option<usize>>>;
    fn selected(&self) -> Option<usize>;
    fn choose(&self, index: usize);
}

/// Lays out like the item inside, and is a radio button for assistive
/// technology if there is a mark around it.
pub(crate) struct ItemRenderObject {
    pub(super) choice: Option<Rc<dyn Choice>>,
    pub(super) enabled: bool,
    size: Size,
}

impl ItemRenderObject {
    pub(super) fn new(choice: Option<Rc<dyn Choice>>, enabled: bool) -> Self {
        Self {
            choice,
            enabled,
            size: Size::ZERO,
        }
    }

    /// The button without its name, which is that of the content.
    pub(crate) fn button(&self) -> Option<AccessibilityProperties> {
        let is_chosen = self.choice.as_ref()?.is_chosen();
        let mut properties = AccessibilityProperties::new(AccessibilityRole::RadioButton)
            .actions(AccessibilityActions::ACTIVATE)
            .selected(is_chosen)
            .disabled(!self.enabled);
        properties.toggled = Some(is_chosen);
        Some(properties)
    }
}

impl ElementRenderObject for ItemRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn takes_layout_of_child(&self) -> bool {
        true
    }

    fn forwards_transitions(&self) -> bool {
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
        match children.first_mut() {
            Some(child) => {
                self.size = child.layout(constraints);
                child.set_position(Point::ZERO);
                self.size
            }
            None => self.layout(constraints),
        }
    }

    fn size(&self) -> Size {
        self.size
    }

    fn perform_accessibility_action(&mut self, _part: u32, action: &AccessibilityAction) -> bool {
        match &self.choice {
            Some(choice) if self.enabled && *action == AccessibilityAction::Activate => {
                choice.choose();
                true
            }
            _ => false,
        }
    }

    fn render(&mut self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Lays out like the content inside, draws the mark below it and the lens above
/// it, and takes the input for all items.
pub(crate) struct MarkRenderObject {
    choices: Box<dyn Choices>,
    places: Vec<Place>,
    core: MarkCore,
    style: MarkStyle,
    enabled: bool,
    /// The item that was chosen when this was described last.
    shown: Option<usize>,
    /// The finger whose press lifts the mark, until it drags.
    finger: Option<u64>,
    focused: bool,
    focus_ring: bool,
    is_behind: bool,
    /// All that the last paint covered.
    painted: Cell<Option<Rect>>,
    size: Size,
}

/// A drag from the press on. In which direction a finger drags follows from the
/// items.
const DRAG: GestureSpec = GestureSpec::Drag(DragGesture::new().minimum_distance(0.0));
/// Between an item and the line that shows the focus.
const RING_GAP: f32 = 2.0;

impl MarkRenderObject {
    pub(super) fn new(choices: Box<dyn Choices>, style: MarkStyle, enabled: bool) -> Self {
        Self {
            choices,
            places: Vec::new(),
            core: MarkCore::default(),
            style,
            enabled,
            shown: None,
            finger: None,
            focused: false,
            focus_ring: false,
            is_behind: false,
            painted: Cell::new(None),
            size: Size::ZERO,
        }
    }

    /// Follow a new description or another selection.
    pub(super) fn follow(
        &mut self,
        selection: &dyn Any,
        style: MarkStyle,
        enabled: bool,
    ) -> UpdateResult {
        self.choices.follow(selection);
        let mut changed = self.style != style || self.enabled != enabled;
        self.style = style;
        self.enabled = enabled;
        if !enabled {
            self.focused = false;
            self.finger = None;
            if self.core.is_held() {
                self.core.drop_press();
                self.begin();
            }
        }
        let selected = self.choices.selected();
        if selected != self.shown {
            (self.core).selection_changed(&self.places[..], self.shown, selected);
            self.shown = selected;
            self.begin();
            changed = true;
        }
        if changed {
            UpdateResult::Updated
        } else {
            UpdateResult::NoChange
        }
    }

    /// Take the items from the phase after the layout.
    pub(crate) fn place(&mut self, places: &dyn Any) {
        let moved = self.choices.take(places, &mut self.places);
        if self.focused && !self.accepts_focus() {
            self.focused = false;
            self.is_behind = true;
        }
        let Some(moved) = moved else {
            return;
        };
        let now = |index: usize| moved.get(index).copied().flatten();
        self.core.items_changed(&self.places[..], now);
        // An item that is new is marked at once.
        let shown = self.shown.and_then(now);
        self.shown = self.choices.selected();
        if shown != self.shown && !self.core.is_held() {
            self.core.finish();
        }
    }

    /// Show some of what was just caused in the next frame.
    fn begin(&mut self) {
        self.core.begin(&self.places[..], self.choices.selected());
        self.is_behind = true;
    }

    /// The item at a point that can be chosen. Any other is like a gap.
    fn item_at(&self, at: Point) -> Option<usize> {
        let is_there = |place: &Place| place.enabled && place.rect.contains(at);
        self.places.iter().position(is_there)
    }

    fn press(&mut self, at: Point) -> bool {
        let Some(item) = self.item_at(at) else {
            return false;
        };
        let selected = self.choices.selected();
        self.core.press(&self.places[..], selected, item, at);
        self.begin();
        true
    }

    fn drag(&mut self, event: &DragEvent) -> bool {
        match event.phase {
            GesturePhase::Started => {
                self.finger = None;
                return self.press(event.start);
            }
            _ if !self.core.is_held() => return false,
            GesturePhase::Moved => {
                self.core.drag(&self.places[..], event.location);
                self.is_behind = true;
            }
            GesturePhase::Ended => {
                self.core.drag(&self.places[..], event.location);
                if let Some(item) = self.core.release() {
                    self.choose(item);
                }
                self.begin();
            }
            GesturePhase::Cancelled => {
                self.core.release();
                self.begin();
            }
        }
        true
    }

    fn choose(&mut self, item: usize) {
        // It may have been disabled while the mark was held over it.
        if self.places.get(item).is_some_and(|place| place.enabled) {
            self.choices.choose(item);
        }
    }

    /// The press of a finger has become something else.
    fn drop_touch(&mut self, id: u64) {
        if self.finger == Some(id) {
            self.finger = None;
            self.core.drop_press();
            self.begin();
        }
    }

    /// The item to go to from the chosen one. In one row or column the arrows of
    /// both directions work.
    fn step(&self, key: KeyCode) -> Option<usize> {
        let is_there = |place: &Rect| place.size.width > 0.0 && place.size.height > 0.0;
        let items = self.places.iter().enumerate();
        let items = items.filter(|(_, place)| place.enabled && is_there(&place.rect));
        let mut items = items.map(|(index, place)| (index, &place.rect));
        let selected = self.choices.selected();
        let from = selected
            .and_then(|index| self.places.get(index))
            .map(|place| place.rect);
        let is_back = matches!(key, KeyCode::Left | KeyCode::Up);
        let (Some(from), false) = (from, matches!(key, KeyCode::Home | KeyCode::End)) else {
            let last = is_back || key == KeyCode::End;
            let item = if last {
                items.next_back()
            } else {
                items.next()
            };
            return item.map(|(index, _)| index);
        };
        let lanes = super::core::lane_directions(&self.places[..]);
        let is_column = match lanes[..] {
            [is_column] => is_column,
            _ => matches!(key, KeyCode::Up | KeyCode::Down),
        };
        let from = from.center();
        let distances = |place: &Rect| {
            let (x, y) = (place.center().x - from.x, place.center().y - from.y);
            let (along, across) = if is_column { (y, x) } else { (x, y) };
            (if is_back { -along } else { along }, across.abs())
        };
        let is_beyond = |place: &Rect| {
            let ((along, across), half) = (distances(place), place.size.height * 0.5);
            // Up and down leave the row, left and right stay in it.
            if is_column {
                along > half
            } else {
                along > 0.0 && across <= half
            }
        };
        let beyond = items.filter(|(index, place)| Some(*index) != selected && is_beyond(place));
        let mut beyond: Vec<_> = beyond.collect();
        let along = |place: &Rect| distances(place).0;
        let nearest = (beyond.iter().map(|(_, place)| *place))
            .min_by(|a, b| along(a).total_cmp(&along(b)))
            .copied();
        if let Some(nearest) = nearest.filter(|_| is_column) {
            // The closest row, and in it what is closest to the side.
            beyond.retain(|(_, place)| {
                let half = place.size.height.max(nearest.size.height) * 0.5;
                (place.center().y - nearest.center().y).abs() <= half
            });
        }
        let cost = |place: &Rect| {
            let (along, across) = distances(place);
            if is_column { across } else { along }
        };
        let next = (beyond.into_iter()).min_by(|(_, a), (_, b)| cost(a).total_cmp(&cost(b)));
        next.map(|(index, _)| index).or(selected)
    }

    fn key(&mut self, event: &KeyEvent) -> bool {
        let KeyEvent::Pressed { keycode, modifiers } = event else {
            return false;
        };
        if modifiers.control || modifiers.alt || modifiers.super_key || modifiers.shift {
            return false;
        }
        let is_step = matches!(
            keycode,
            KeyCode::Left
                | KeyCode::Right
                | KeyCode::Up
                | KeyCode::Down
                | KeyCode::Home
                | KeyCode::End
        );
        let takes_first = *keycode == KeyCode::Space && self.choices.selected().is_none();
        if (!is_step && !takes_first) || self.places.is_empty() {
            return false;
        }
        if !self.core.is_held()
            && let Some(item) = self.step(*keycode)
        {
            self.choose(item);
        }
        true
    }

    fn look(&self) -> Look {
        let selected = self.choices.selected();
        let Size { width, height } = (self.core)
            .size_of_item(&self.places[..], selected)
            .unwrap_or(Size::new(24.0, 24.0));
        let short = width.min(height).max(1.0);
        // A wide row would seem to jump out of a list.
        let wide = (width / height.max(1.0) - 2.5).clamp(0.0, 1.0);
        let mix = |usual: f32, for_wide: f32| usual + (for_wide - usual) * wide;
        let growth = (0.18 * short).clamp(3.0, 7.0);
        let fill = self.style.color();
        let shown = if self.enabled { 1.0 } else { 0.5 };
        Look {
            fill: fill.with_opacity(fill.a * shown),
            gel: fill.with_opacity(1.0),
            radius: self.style.radius.min(short * 0.5),
            inset: Size::ZERO,
            growth: Size::new(2.0 * mix(growth, 7.0), 2.0 * mix(growth, 4.0)),
            strength: mix(0.5 + 0.5 * ((short - 24.0) / 12.0).clamp(0.0, 1.0), 0.5),
        }
    }

    fn shape(&self, look: &Look) -> Option<Shape> {
        (self.core).shape(&self.places[..], self.choices.selected(), look)
    }

    /// Where the focus is shown: around the mark, or the first item that can be
    /// chosen.
    fn ring(&self, shape: Option<&Shape>) -> Option<(Rect, f32)> {
        if !(self.focused && self.focus_ring) {
            return None;
        }
        let (rect, radius) = match shape {
            Some(shape) => (shape.rect, shape.radius),
            None => {
                let first = self.places.iter().find(|place| place.enabled)?;
                (first.rect, self.style.radius)
            }
        };
        let around = Rect::from_xywh(
            rect.left() - RING_GAP,
            rect.top() - RING_GAP,
            rect.size.width + 2.0 * RING_GAP,
            rect.size.height + 2.0 * RING_GAP,
        );
        Some((around, radius + RING_GAP))
    }

    /// All that this draws now, with the shadow.
    fn covered(&self, look: &Look, shape: Option<&Shape>) -> Option<Rect> {
        let ring = self.ring(shape).map(|(rect, _)| {
            let line = Size::new(rect.size.width + 4.0, rect.size.height + 4.0);
            Rect::new(Point::new(rect.left() - 2.0, rect.top() - 2.0), line)
        });
        let moving = (self.core).changed_bounds(&self.places[..], shape, look);
        let resting = shape.map(|shape| shape.rect);
        [ring, moving, resting].into_iter().flatten().reduce(union)
    }
}

impl ElementRenderObject for MarkRenderObject {
    fn has_visual_animation(&self) -> bool {
        self.core.is_moving()
    }

    fn advance_visual_animation(&mut self, elapsed: Duration) -> bool {
        let selected = self.choices.selected();
        self.core.advance(elapsed, &self.places[..], selected)
    }

    fn finish_visual_animation(&mut self) -> bool {
        self.core.finish()
    }

    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn takes_layout_of_child(&self) -> bool {
        true
    }

    fn forwards_transitions(&self) -> bool {
        true
    }

    fn owns_view_state(&self) -> bool {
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
        match children.first_mut() {
            Some(child) => {
                self.size = child.layout(constraints);
                child.set_position(Point::ZERO);
                self.size
            }
            None => self.layout(constraints),
        }
    }

    fn size(&self) -> Size {
        self.size
    }

    fn update_needs_subtree_paint(&self) -> bool {
        false
    }

    fn paint(&self, ctx: &mut PaintContext, origin: Point) -> bool {
        let look = self.look();
        let shape = self.shape(&look);
        let places = &self.places[..];
        (self.core).paint_below(ctx, origin, places, shape.as_ref(), &look);
        self.painted.set(self.covered(&look, shape.as_ref()));
        true
    }

    fn paint_overlay(&self, ctx: &mut PaintContext<'_>, origin: Point) -> bool {
        let look = self.look();
        let shape = self.shape(&look);
        self.core.paint_above(ctx, origin, shape.as_ref(), &look);
        if let Some((ring, radius)) = self.ring(shape.as_ref()) {
            style::keyboard_focus(ctx, shifted(ring, origin), radius, None);
        }
        true
    }

    fn reads_backdrop(&self) -> bool {
        !self.core.is_at_rest() && self.core.shows_lens(&self.look())
    }

    fn paint_outsets(&self) -> EdgeInsets {
        let look = self.look();
        let Some(all) = self.covered(&look, self.shape(&look).as_ref()) else {
            return EdgeInsets::ZERO;
        };
        EdgeInsets::new(
            (-all.left()).max(0.0),
            (-all.top()).max(0.0),
            (all.right() - self.size.width).max(0.0),
            (all.bottom() - self.size.height).max(0.0),
        )
    }

    fn self_paint_bounds(&self, origin: Point) -> Option<Rect> {
        let look = self.look();
        let now = self.covered(&look, self.shape(&look).as_ref());
        let all = [now, self.painted.get()].into_iter().flatten();
        let nothing = Rect::from_xywh(0.0, 0.0, 0.0, 0.0);
        Some(shifted(all.reduce(union).unwrap_or(nothing), origin))
    }

    /// The content has the hit region.
    fn hit_test(&self, _point: Point) -> bool {
        false
    }

    fn accepts_focus(&self) -> bool {
        self.enabled && self.places.iter().any(|place| place.enabled)
    }

    fn has_focus(&self) -> bool {
        self.focused
    }

    fn focus_changed(&mut self, focused: bool, visible: bool) -> bool {
        self.focused = focused && self.enabled;
        let shown = self.focused && visible;
        self.is_behind |= ::core::mem::replace(&mut self.focus_ring, shown) != shown;
        false
    }

    fn takes_repaint(&mut self) -> bool {
        ::core::mem::take(&mut self.is_behind)
    }

    fn gestures(&self) -> &[GestureSpec] {
        if self.enabled { &[DRAG] } else { &[] }
    }

    fn handle_gesture(&mut self, gesture: &GestureInput) -> bool {
        match gesture {
            GestureInput::Drag(event) if self.enabled => self.drag(event),
            _ => false,
        }
    }

    fn touch_drag_axis(&self, at: Point) -> Option<TouchDragAxis> {
        let item = self.item_at(at).filter(|_| self.enabled)?;
        Some(if super::core::is_in_column(&self.places[..], item) {
            TouchDragAxis::Vertical
        } else {
            TouchDragAxis::Horizontal
        })
    }

    fn yields_drag_to_scroll(&self) -> bool {
        true
    }

    fn handle_event(&mut self, event: &Event, phase: Phase) -> bool {
        if !self.enabled || phase == Phase::Capture {
            return false;
        }
        match event {
            // The drag that begins here does the rest.
            Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x,
                y,
                ..
            }) => self.item_at(Point::new(*x, *y)).is_some(),
            Event::Touch(change) => match change.phase {
                TouchPhase::Down if !self.core.is_held() => {
                    let is_pressed = self.press(Point::new(change.x, change.y));
                    self.finger = is_pressed.then_some(change.id);
                    is_pressed
                }
                // The tap that this belongs to comes next.
                TouchPhase::Up if self.finger == Some(change.id) => {
                    self.finger = None;
                    self.core.release();
                    self.is_behind = true;
                    true
                }
                TouchPhase::Cancel => {
                    self.drop_touch(change.id);
                    false
                }
                _ => false,
            },
            Event::TouchGesture(TouchGesture::CancelPress { id }) => {
                self.drop_touch(*id);
                false
            }
            // Whoever looks at the lens for a while chooses as well.
            Event::TouchGesture(
                TouchGesture::Tap { x, y, .. } | TouchGesture::LongPress { x, y, .. },
            ) => {
                let Some(item) = self.item_at(Point::new(*x, *y)) else {
                    return false;
                };
                self.choose(item);
                true
            }
            Event::Keyboard(event) if phase == Phase::Target => self.key(event),
            _ => false,
        }
    }

    fn event_needs_update(&self) -> bool {
        false
    }

    fn accessibility(&self) -> Option<AccessibilityInfo> {
        let properties = AccessibilityProperties::new(AccessibilityRole::RadioGroup)
            .actions(AccessibilityActions::FOCUS)
            .disabled(!self.enabled);
        Some(properties.into())
    }

    fn render(&mut self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
