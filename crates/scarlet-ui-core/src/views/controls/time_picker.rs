use super::field::{self, PopupRenderObject};
use super::steady::{self, Room};
use super::{
    CalendarFormat, Control, ControlView, Date, DatePicker, DateTime, Interaction, Time, TimeFormat,
};
use crate::accessibility::{
    AccessibilityAction, AccessibilityActions, AccessibilityInfo, AccessibilityPart,
    AccessibilityProperties, AccessibilityRole,
};
use crate::animation::{Animated, Animation};
use crate::color::{Color, ColorPalette};
use crate::element::{ComponentElement, Element, LayoutConstraints, RenderElement};
use crate::event::{GesturePhase, KeyCode, TouchDragAxis, WHEEL_LINE};
use crate::geometry::{Alignment, Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::state::{Binding, Listenable, State, generate_state_id};
use crate::view::{View, ViewExt};
use crate::views::{HStack, motion, style};
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;
use core::ops::RangeInclusive;
use core::time::Duration;

/// Shows a time and opens columns to choose another one.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let alarm = State::new(StateId::new(1), Time::new(6, 30, 0).unwrap());
/// let view = TimePicker::new(alarm)
///     .minute_step(5)
///     .format(TimeFormat::english().twelve_hour(true));
/// ```
///
/// The columns can be dragged, clicked and turned with the wheel, and take
/// digits. The up and down arrow keys change a column, the others and Tab go to
/// the next one. For a day and a time, see [`DateTimePicker`].
#[derive(Clone)]
pub struct TimePicker {
    options: Options,
    label: String,
    is_open: State<bool>,
}

#[derive(Clone)]
struct Options {
    time: State<Time>,
    range: Option<(Time, Time)>,
    minute_step: u8,
    seconds: bool,
    format: TimeFormat,
    enabled: bool,
    on_change: Option<Rc<dyn Fn(Time)>>,
}

impl Options {
    fn within(&self, time: Time) -> Time {
        match self.range {
            Some((first, last)) => time.min(last).max(first),
            None => time,
        }
    }

    fn choose(&self, time: Time) {
        if self.time.get() != time {
            self.time.set(time);
            if let Some(callback) = &self.on_change {
                callback(time);
            }
        }
    }

    fn text(&self, time: Time) -> String {
        self.format.time_text(time, self.seconds)
    }

    /// The next multiple of the step, which has another hour after the last one.
    fn stepped(&self, up: bool) -> Time {
        let time = self.time.get();
        let step = i64::from(self.minute_step) * 60;
        let seconds = i64::from(time.to_seconds());
        let next = if up {
            (seconds.div_euclid(step) + 1) * step
        } else {
            (seconds + step - 1).div_euclid(step) * step - step
        };
        if self.range.is_some() {
            // Not from the evening to the morning.
            let last = i64::from(Time::MAX.to_seconds());
            return self.within(Time::from_seconds(next.clamp(0, last)));
        }
        Time::from_seconds(next)
    }
}

impl TimePicker {
    pub fn new(time: impl Into<Binding<Time>>) -> Self {
        Self {
            options: Options {
                time: time.into().into_state(),
                range: None,
                minute_step: 1,
                seconds: false,
                format: TimeFormat::default(),
                enabled: true,
                on_change: None,
            },
            label: String::new(),
            is_open: State::new(generate_state_id(), false),
        }
    }

    /// The first and the last time that can be chosen, on one day.
    pub fn range(mut self, range: RangeInclusive<Time>) -> Self {
        self.options.range = Some((*range.start(), *range.end()));
        self
    }

    /// Offer only every so many minutes, 1 unless set. It should divide an hour.
    pub fn minute_step(mut self, minutes: u8) -> Self {
        self.options.minute_step = minutes.clamp(1, 30);
        self
    }

    /// Show seconds and let them be chosen.
    pub fn seconds(mut self, seconds: bool) -> Self {
        self.options.seconds = seconds;
        self
    }

    /// How times are written, and whether hours count to 12 or to 24.
    pub fn format(mut self, format: TimeFormat) -> Self {
        self.options.format = format;
        self
    }

    /// What the time is for, for assistive technology. It is not shown.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// Called with the new time when the user changes it.
    pub fn on_change(mut self, callback: impl Fn(Time) + 'static) -> Self {
        self.options.on_change = Some(Rc::new(callback));
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.options.enabled = enabled;
        self
    }
}

impl View for TimePicker {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| PopupRenderObject::new(&view.is_open, ()),
            |object, view| object.follow(&view.is_open),
            |view| {
                let picker = view.clone();
                let field = TimeField(view.clone()).popover(view.is_open.clone(), move || {
                    TimeColumns(picker.clone()).padding(8.0)
                });
                alloc::vec![Box::new(field)]
            },
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The part of a [`TimePicker`] that is always there.
#[derive(Clone)]
struct TimeField(TimePicker);

impl View for TimeField {
    fn create_element(&self) -> Box<dyn Element> {
        self.control_element()
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.0.options.time]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl ControlView for TimeField {
    type Control = TimeFieldControl;

    fn control(&self) -> TimeFieldControl {
        let options = &self.0.options;
        TimeFieldControl {
            text: options.text(options.time.get()),
            room: Room::default(),
            view: self.0.clone(),
        }
    }

    fn enabled(&self) -> bool {
        self.0.options.enabled
    }
}

struct TimeFieldControl {
    view: TimePicker,
    text: String,
    /// For the widest time.
    room: Room,
}

impl TimeFieldControl {
    fn room(&mut self) -> f32 {
        let options = &self.view.options;
        self.room
            .in_control(|width| options.format.widest_time(options.seconds, width))
    }
}

impl Control for TimeFieldControl {
    fn measure(&mut self, constraints: LayoutConstraints) -> Size {
        let room = self.room();
        field::measure(&self.text, room, constraints)
    }

    fn paint(&self, ctx: &mut PaintContext, bounds: Rect, state: &Interaction) {
        field::paint(ctx, bounds, state, &self.text, |ctx, icon, color| {
            let center = icon.center();
            ctx.stroke_rounded_rect(icon, icon.size.width / 2.0, 1.3, color);
            let hands = [(0.0, -4.0), (0.0, 0.0), (2.8, 1.6)];
            let hands = hands.map(|(x, y)| Point::new(center.x + x, center.y + y));
            ctx.stroke_line(hands.to_vec(), 1.3, color);
        });
    }

    fn activate(&mut self, _at: Option<Point>) {
        self.view.is_open.set(true);
    }

    fn key(&mut self, key: KeyCode) -> bool {
        let options = &self.view.options;
        match key {
            KeyCode::Up => options.choose(options.stepped(true)),
            KeyCode::Down => options.choose(options.stepped(false)),
            _ => return false,
        }
        true
    }

    fn accessibility(&self) -> AccessibilityInfo {
        AccessibilityProperties::new(AccessibilityRole::Button)
            .label(self.view.label.as_str())
            .value(self.text.as_str())
            .actions(AccessibilityActions::ACTIVATE)
            .into()
    }

    fn replace(&mut self, new: Self) -> bool {
        let mut changed = self.text != new.text;
        let (old, options) = (&self.view.options, &new.view.options);
        let same =
            old.seconds == options.seconds && old.format.writes_as(&options.format, old.seconds);
        let room = self.room();
        let kept = core::mem::replace(self, new).room;
        if same {
            self.room = kept;
        } else {
            changed |= self.room() != room;
        }
        changed
    }
}

/// Rows above and below the chosen one.
const AROUND: f32 = 2.0;
const GAP: f32 = 14.0;
const FONT_SIZE: f32 = 16.0;
/// How far a finger that lets go sends a column, in seconds of its speed, and
/// at most in rows.
const FLING: f32 = 0.18;
const MAX_FLING: f32 = 12.0;

fn row_height() -> f32 {
    style::touch_target(30.0)
}

/// What is in the popover: a column for each part of the time.
#[derive(Clone)]
struct TimeColumns(TimePicker);

impl View for TimeColumns {
    fn create_element(&self) -> Box<dyn Element> {
        self.control_element()
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.0.options.time]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl ControlView for TimeColumns {
    type Control = ColumnsControl;

    fn control(&self) -> ColumnsControl {
        ColumnsControl::new(self.0.clone())
    }

    fn enabled(&self) -> bool {
        self.0.options.enabled
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Unit {
    Hour,
    Minute,
    Second,
    Period,
}

struct Column {
    unit: Unit,
    /// How many rows it still has to turn until it shows the time.
    behind: Animated<f32>,
}

/// A column that the pointer or a finger has hold of.
struct Hold {
    column: usize,
    /// Where it began, and what the column showed there.
    y: f32,
    row: f32,
    has_moved: bool,
    /// For its speed, in rows a second.
    seen: f32,
    speed: f32,
}

struct ColumnsControl {
    view: TimePicker,
    time: Time,
    columns: Vec<Column>,
    /// The column that takes the keys.
    active: usize,
    /// The first digit of a number that can still get another one.
    typed: Option<u8>,
    hold: Option<Hold>,
    /// The column that a wheel or a touchpad moved, and how far since the last row.
    scrolled: (usize, f32),
}

impl ColumnsControl {
    fn new(view: TimePicker) -> Self {
        let options = &view.options;
        let mut units = alloc::vec![Unit::Hour, Unit::Minute];
        if options.seconds {
            units.push(Unit::Second);
        }
        if options.format.twelve_hour {
            let place = if options.format.period_first {
                0
            } else {
                units.len()
            };
            units.insert(place, Unit::Period);
        }
        let columns = units
            .into_iter()
            .map(|unit| Column {
                unit,
                behind: Animated::new(0.0),
            })
            .collect();
        Self {
            time: options.time.get(),
            columns,
            active: 0,
            typed: None,
            hold: None,
            scrolled: (0, 0.0),
            view,
        }
    }

    fn units(&self) -> impl Iterator<Item = Unit> + '_ {
        self.columns.iter().map(|column| column.unit)
    }

    fn step(&self) -> i32 {
        i32::from(self.view.options.minute_step)
    }

    fn rows(&self, unit: Unit) -> i32 {
        match unit {
            Unit::Hour if self.view.options.format.twelve_hour => 12,
            Unit::Hour => 24,
            Unit::Minute => (60 + self.step() - 1) / self.step(),
            Unit::Second => 60,
            Unit::Period => 2,
        }
    }

    /// The row of a time.
    fn row(&self, unit: Unit, time: Time) -> i32 {
        match unit {
            Unit::Hour => i32::from(time.hour()) % self.rows(unit),
            Unit::Minute => i32::from(time.minute()) / self.step(),
            Unit::Second => i32::from(time.second()),
            Unit::Period => i32::from(time.hour()) / 12,
        }
    }

    /// The current time with another row in one column.
    fn time_at(&self, unit: Unit, row: i32) -> Time {
        let time = self.time;
        let (mut hour, mut minute, mut second) = (time.hour(), time.minute(), time.second());
        let row = row as u8;
        match unit {
            Unit::Hour if self.view.options.format.twelve_hour => hour = hour / 12 * 12 + row,
            Unit::Hour => hour = row,
            Unit::Minute => minute = row * self.view.options.minute_step,
            Unit::Second => second = row,
            Unit::Period => hour = hour % 12 + 12 * row,
        }
        Time::new(hour, minute, second).unwrap_or(time)
    }

    /// Whether some time with this row can be chosen.
    fn allows(&self, unit: Unit, row: i32) -> bool {
        let Some((first, last)) = self.view.options.range else {
            return true;
        };
        let time = self.time_at(unit, row);
        let seconds = match unit {
            Unit::Hour => 3600,
            Unit::Minute => self.step() as u32 * 60,
            Unit::Second => 1,
            Unit::Period => 12 * 3600,
        };
        let start = time.to_seconds() / seconds * seconds;
        start <= last.to_seconds() && start + seconds > first.to_seconds()
    }

    fn row_text(&self, unit: Unit, row: i32) -> String {
        let format = &self.view.options.format;
        match unit {
            Unit::Hour => format.hour_text(row as u8),
            // A time that is between two steps shows as it is.
            Unit::Minute if row == self.row(unit, self.time) => {
                alloc::format!("{:02}", self.time.minute())
            }
            Unit::Minute => alloc::format!("{:02}", row * self.step()),
            Unit::Second => alloc::format!("{row:02}"),
            Unit::Period => format.periods[row.clamp(0, 1) as usize].clone(),
        }
    }

    fn width(unit: Unit) -> f32 {
        if unit == Unit::Period { 52.0 } else { 44.0 }
    }

    /// The left edge and the width of each column.
    fn places(&self) -> Vec<(f32, f32)> {
        let mut left = 0.0;
        self.units()
            .map(|unit| {
                let width = Self::width(unit);
                let place = (left, width);
                left += width + GAP;
                place
            })
            .collect()
    }

    fn column_at(&self, x: f32) -> usize {
        let places = self.places();
        let is_before = |(left, width): &&(f32, f32)| x >= left + width + GAP / 2.0;
        let index = places.iter().take_while(is_before).count();
        index.min(places.len() - 1)
    }

    /// The row in the middle of a column now, on its way or not.
    fn shown(&self, column: usize) -> f32 {
        let column = &self.columns[column];
        self.row(column.unit, self.time) as f32 + column.behind.value()
    }

    /// Hours and minutes go around.
    fn wrapped(&self, unit: Unit, row: i32) -> i32 {
        let rows = self.rows(unit);
        if unit == Unit::Period {
            row.clamp(0, rows - 1)
        } else {
            row.rem_euclid(rows)
        }
    }

    /// Show another time. The columns go there from where they are.
    fn show(&mut self, time: Time, glide: Option<Animation>) {
        for index in 0..self.columns.len() {
            let unit = self.columns[index].unit;
            let mut behind = self.shown(index) - self.row(unit, time) as f32;
            if unit != Unit::Period {
                // The shorter way around.
                let rows = self.rows(unit) as f32;
                behind -= libm::roundf(behind / rows) * rows;
            }
            self.turn(index, behind, glide);
        }
        self.time = time;
    }

    fn turn(&mut self, column: usize, behind: f32, glide: Option<Animation>) {
        let shown = &mut self.columns[column].behind;
        *shown = Animated::new(behind);
        motion::move_to(shown, 0.0, glide);
    }

    /// Choose a row, which can be beyond the first and the last one. `shown` is
    /// what the column shows now.
    fn choose(&mut self, column: usize, row: i32, shown: f32, glide: Option<Animation>) {
        let unit = self.columns[column].unit;
        let wanted = self.wrapped(unit, row);
        let time = self.view.options.within(self.time_at(unit, wanted));
        self.show(time, glide);
        if self.row(unit, time) == wanted {
            // Also more than once around.
            self.turn(column, shown - row as f32, glide);
        }
        self.view.options.choose(time);
    }

    /// Choose a row a few further on.
    fn step_by(&mut self, column: usize, rows: i32) {
        let row = self.row(self.columns[column].unit, self.time) + rows;
        let shown = self.shown(column);
        self.choose(column, row, shown, glide(1.0));
    }

    /// Choose the row at a point, if it can be seen there.
    fn choose_at(&mut self, at: Point) {
        let column = self.column_at(at.x);
        let unit = self.columns[column].unit;
        let shown = self.shown(column);
        let middle = AROUND + 0.5;
        let row = libm::roundf(shown + at.y / row_height() - middle) as i32;
        self.active = column;
        if self.wrapped(unit, row) == row || unit != Unit::Period {
            self.choose(column, row, shown, glide(1.0));
        }
    }

    fn follow_hold(&mut self, y: f32) {
        let Some(hold) = &mut self.hold else {
            return;
        };
        let height = row_height();
        hold.has_moved |= (y - hold.y).abs() > 3.0;
        if !hold.has_moved {
            return;
        }
        let column = hold.column;
        let shown = hold.row + (hold.y - y) / height;
        let unit = self.columns[column].unit;
        let limit = if unit == Unit::Period {
            shown.clamp(-0.3, 1.3)
        } else {
            shown
        };
        let row = libm::roundf(limit) as i32;
        self.choose(column, row, limit, None);
        let behind = if self.row(unit, self.time) == self.wrapped(unit, row) {
            limit - row as f32
        } else {
            // Beyond the range, where it only gives way a little.
            let way = limit - self.row(unit, self.time) as f32;
            let rows = self.rows(unit) as f32;
            (way - libm::roundf(way / rows) * rows).clamp(-0.4, 0.4)
        };
        self.columns[column].behind = Animated::new(behind);
    }

    fn done(&self) {
        self.view.is_open.set(false);
    }

    fn activate_column(&mut self, column: usize) {
        self.active = column;
        self.typed = None;
    }
}

fn glide(rows: f32) -> Option<Animation> {
    // Further takes a little longer, but never long.
    let time = 160.0 + 20.0 * rows.min(MAX_FLING);
    Some(Animation::ease_out(Duration::from_millis(time as u64)))
}

impl Control for ColumnsControl {
    fn measure(&mut self, _: LayoutConstraints) -> Size {
        let (left, width) = self.places().last().copied().unwrap_or_default();
        Size::new(left + width, (2.0 * AROUND + 1.0) * row_height())
    }

    fn paint(&self, ctx: &mut PaintContext, bounds: Rect, state: &Interaction) {
        let palette = ColorPalette::current();
        let height = row_height();
        let middle = bounds.center().y;
        let band_height = height.min(34.0) - 2.0;
        let band = Rect::from_xywh(
            bounds.left(),
            middle - band_height / 2.0,
            bounds.size.width,
            band_height,
        );
        ctx.fill_rounded_rect(band, 8.0, palette.text_primary().with_opacity(0.08));
        let color = state.text_color(&palette);
        let draw = |ctx: &mut PaintContext, center: f32, y: f32, text: &str, color: Color| {
            let x = center - steady::width(text, FONT_SIZE) / 2.0;
            let top = y - height / 2.0 + style::control_text_y(height, FONT_SIZE);
            steady::draw(ctx, Point::new(x, top), text, color, FONT_SIZE);
        };
        ctx.push_clip(bounds);
        for (index, (left, width)) in self.places().into_iter().enumerate() {
            let unit = self.columns[index].unit;
            let left = bounds.left() + left;
            let center = left + width / 2.0;
            let shown = self.shown(index);
            let reach = libm::ceilf(AROUND + 0.5) as i32;
            let nearest = libm::roundf(shown) as i32;
            for row in nearest - reach..=nearest + reach {
                let distance = row as f32 - shown;
                let real = self.wrapped(unit, row);
                if distance.abs() > AROUND + 0.8 || (unit == Unit::Period && real != row) {
                    continue;
                }
                let y = middle + distance * height;
                let cell = Rect::from_xywh(left, y - band_height / 2.0, width, band_height);
                let allowed = self.allows(unit, real);
                let is_hovered = state.enabled
                    && allowed
                    && self.hold.is_none()
                    && state.hovered.is_some_and(|at| {
                        let row = Rect::from_xywh(left, y - height / 2.0, width, height);
                        row.contains(at)
                    });
                if is_hovered && distance.abs() > 0.5 {
                    let face = palette.text_primary().with_opacity(0.06);
                    ctx.fill_rounded_rect(cell, 8.0, face);
                }
                let strength = (1.0 - 0.36 * distance.abs()).clamp(0.12, 1.0);
                let strength = if allowed { strength } else { strength * 0.35 };
                let text = self.row_text(unit, real);
                draw(
                    ctx,
                    center,
                    y,
                    &text,
                    color.with_opacity(color.a * strength),
                );
            }
            let is_followed = matches!(
                (unit, self.columns.get(index + 1).map(|column| column.unit)),
                (Unit::Hour, Some(Unit::Minute)) | (Unit::Minute, Some(Unit::Second))
            );
            if is_followed {
                let x = left + width + GAP / 2.0;
                // On the height of digits instead of small letters.
                draw(ctx, x, middle - 1.0, ":", color);
            }
            if state.focus_ring && index == self.active {
                let cell = Rect::from_xywh(left, band.top(), width, band_height);
                style::keyboard_focus(ctx, cell, 8.0, None);
            }
        }
        ctx.pop_clip();
    }

    fn activate(&mut self, at: Option<Point>) {
        self.typed = None;
        match at {
            Some(at) => self.choose_at(at),
            // The keys have chosen already.
            None => self.done(),
        }
    }

    fn drag_axis(&self, _: Point) -> Option<TouchDragAxis> {
        Some(TouchDragAxis::Vertical)
    }

    fn drag(&mut self, at: Point, phase: GesturePhase) {
        match phase {
            GesturePhase::Started => {
                let column = self.column_at(at.x);
                self.activate_column(column);
                let row = self.shown(column);
                self.hold = Some(Hold {
                    column,
                    y: at.y,
                    row,
                    has_moved: false,
                    seen: row,
                    speed: 0.0,
                });
            }
            GesturePhase::Moved => self.follow_hold(at.y),
            GesturePhase::Ended | GesturePhase::Cancelled => {
                self.follow_hold(at.y);
                let Some(hold) = self.hold.take() else {
                    return;
                };
                if !hold.has_moved {
                    if phase == GesturePhase::Ended {
                        self.choose_at(at);
                    }
                    return;
                }
                let shown = self.shown(hold.column);
                let fling = (hold.speed * FLING).clamp(-MAX_FLING, MAX_FLING);
                let unit = self.columns[hold.column].unit;
                let fling = if phase == GesturePhase::Ended && unit != Unit::Period {
                    libm::roundf(fling)
                } else {
                    0.0
                };
                let row = self.row(unit, self.time) + fling as i32;
                self.choose(hold.column, row, shown, glide(fling.abs()));
            }
        }
    }

    fn wheel(&mut self, at: Point, delta: f32, in_steps: bool) -> bool {
        let column = self.column_at(at.x);
        // As everywhere else, up brings what is above.
        let row = if in_steps { WHEEL_LINE } else { row_height() };
        // What is left of a row is not for another column, nor for the way back.
        let far = match self.scrolled {
            (last, rest) if last == column && rest * delta <= 0.0 => rest - delta,
            _ => -delta,
        };
        let rows = libm::truncf(far / row);
        self.scrolled = (column, far - rows * row);
        let rows = rows as i32;
        if rows != 0 {
            self.activate_column(column);
            self.step_by(column, rows);
        }
        true
    }

    fn key(&mut self, key: KeyCode) -> bool {
        self.typed = None;
        match key {
            // As with every other number, up is more.
            KeyCode::Up => self.step_by(self.active, 1),
            KeyCode::Down => self.step_by(self.active, -1),
            KeyCode::Left => self.active = self.active.saturating_sub(1),
            KeyCode::Right => self.active = (self.active + 1).min(self.columns.len() - 1),
            _ => return false,
        }
        true
    }

    fn next_part(&mut self, backwards: bool) -> bool {
        let next = if backwards {
            self.active.checked_sub(1)
        } else {
            Some(self.active + 1).filter(|next| *next < self.columns.len())
        };
        let Some(next) = next else {
            return false;
        };
        self.activate_column(next);
        true
    }

    fn type_char(&mut self, c: char) -> bool {
        let column = self.active;
        let unit = self.columns[column].unit;
        let shown = self.shown(column);
        if unit == Unit::Period {
            let row = match c.to_ascii_lowercase() {
                'a' => 0,
                'p' => 1,
                _ => return false,
            };
            self.choose(column, row, shown, glide(1.0));
            return true;
        }
        let Some(digit) = c.to_digit(10).map(|digit| digit as u8) else {
            return false;
        };
        let twelve_hour = self.view.options.format.twelve_hour;
        let last = match unit {
            Unit::Hour if twelve_hour => 12,
            Unit::Hour => 23,
            _ => 59,
        };
        let number = (self.typed.take())
            .map(|first| first * 10 + digit)
            .filter(|number| *number <= last);
        let is_whole = number.is_some() || digit * 10 > last;
        let number = number.unwrap_or(digit);
        if !(unit == Unit::Hour && twelve_hour && number == 0) {
            let row = match unit {
                Unit::Hour => i32::from(number) % self.rows(unit),
                Unit::Minute => i32::from(number) / self.step(),
                _ => i32::from(number),
            };
            // The first digit alone can be out of the range, which would also
            // change the other parts.
            let time = self.time_at(unit, row);
            if is_whole || self.view.options.within(time) == time {
                self.choose(column, row, shown, glide(1.0));
            }
        }
        if is_whole {
            self.next_part(false);
        } else {
            self.typed = Some(digit);
        }
        true
    }

    fn is_moving(&self) -> bool {
        // The speed of what is held has to be known when it is let go.
        self.hold.is_some() || self.columns.iter().any(|column| column.behind.is_active())
    }

    fn advance(&mut self, elapsed: Option<Duration>) -> bool {
        if let (Some(hold), Some(elapsed)) = (&self.hold, elapsed)
            && !elapsed.is_zero()
        {
            let column = &self.columns[hold.column];
            let rows = self.rows(column.unit) as f32;
            let shown = self.shown(hold.column);
            let way = shown - hold.seen;
            let way = way - libm::roundf(way / rows) * rows;
            let speed = 0.5 * (hold.speed + way / elapsed.as_secs_f32());
            if let Some(hold) = &mut self.hold {
                hold.seen = shown;
                hold.speed = speed;
            }
        }
        let mut moved = false;
        for column in &mut self.columns {
            moved |= motion::advance(&mut column.behind, elapsed);
        }
        moved
    }

    fn accessibility(&self) -> AccessibilityInfo {
        let options = &self.view.options;
        let mut info = AccessibilityInfo::from(
            AccessibilityProperties::new(AccessibilityRole::Group)
                .label(self.view.label.as_str())
                .value(options.text(self.time)),
        );
        let height = (2.0 * AROUND + 1.0) * row_height();
        let places = self.places();
        info.parts = (self.units().zip(places).enumerate())
            .map(|(index, (unit, (left, width)))| {
                let properties = AccessibilityProperties::new(AccessibilityRole::Stepper)
                    .label(options.format.names[unit as usize].as_str())
                    .value(self.row_text(unit, self.row(unit, self.time)))
                    .actions(AccessibilityActions::ADJUST);
                let place = Rect::from_xywh(left, 0.0, width, height);
                AccessibilityPart::new(index as u32 + 1, place, properties)
            })
            .collect();
        info.focused_part = Some(self.active as u32 + 1);
        info
    }

    fn act(&mut self, part: u32, action: &AccessibilityAction) -> bool {
        let Some(column) = (part as usize).checked_sub(1) else {
            return false;
        };
        let rows = match action {
            AccessibilityAction::Increment => 1,
            AccessibilityAction::Decrement => -1,
            _ => return false,
        };
        if column < self.columns.len() {
            self.step_by(column, rows);
        }
        true
    }

    fn replace(&mut self, new: Self) -> bool {
        if !self.units().eq(new.units()) {
            *self = new;
            return true;
        }
        let (old, options) = (&self.view.options, &new.view.options);
        let same_look = old.range == options.range
            && old.minute_step == options.minute_step
            && old.format.periods == options.format.periods;
        let changed = self.time != new.time || !same_look;
        self.view = new.view;
        if self.time != new.time {
            self.show(new.time, glide(1.0));
        }
        changed
    }
}

/// Shows a day and a time, each of which opens what it is chosen with.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let day = Date::new(2028, 2, 29).unwrap();
/// let start = DateTime::new(day, Time::new(9, 30, 0).unwrap());
/// let last = DateTime::new(day.add_days(30), Time::new(18, 0, 0).unwrap());
/// let view = DateTimePicker::new(State::new(StateId::new(1), start))
///     .range(start..=last)
///     .minute_step(15);
/// ```
#[derive(Clone)]
pub struct DateTimePicker {
    at: State<DateTime>,
    range: Option<(DateTime, DateTime)>,
    today: Option<Date>,
    date_format: CalendarFormat,
    time: TimePicker,
    date_label: String,
    on_change: Option<Rc<dyn Fn(DateTime)>>,
}

impl DateTimePicker {
    pub fn new(at: impl Into<Binding<DateTime>>) -> Self {
        let at = at.into().into_state();
        Self {
            time: TimePicker::new(at.bind(|at| &mut at.time)),
            at,
            range: None,
            today: None,
            date_format: CalendarFormat::default(),
            date_label: String::new(),
            on_change: None,
        }
    }

    /// The first and the last moment that can be chosen.
    pub fn range(mut self, range: RangeInclusive<DateTime>) -> Self {
        self.range = Some((*range.start(), *range.end()));
        self
    }

    /// Mark this day.
    pub fn today(mut self, today: Date) -> Self {
        self.today = Some(today);
        self
    }

    /// Offer only every so many minutes, see [`TimePicker::minute_step`].
    pub fn minute_step(mut self, minutes: u8) -> Self {
        self.time = self.time.minute_step(minutes);
        self
    }

    /// Show seconds and let them be chosen.
    pub fn seconds(mut self, seconds: bool) -> Self {
        self.time = self.time.seconds(seconds);
        self
    }

    /// How days and times are written.
    pub fn format(mut self, date: CalendarFormat, time: TimeFormat) -> Self {
        self.date_format = date;
        self.time = self.time.format(time);
        self
    }

    /// What the day and the time are for, for assistive technology. They are not
    /// shown.
    pub fn labels(mut self, date: impl Into<String>, time: impl Into<String>) -> Self {
        self.date_label = date.into();
        self.time = self.time.label(time);
        self
    }

    /// Called with the new day and time when the user changes one of them.
    pub fn on_change(mut self, callback: impl Fn(DateTime) + 'static) -> Self {
        self.on_change = Some(Rc::new(callback));
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.time = self.time.enabled(enabled);
        self
    }

    fn pickers(&self) -> impl View + Clone + use<> {
        let range = self.range;
        let day = self.at.bind_map(
            |at| at.date,
            move |at, date| {
                at.date = date;
                if let Some((first, last)) = range {
                    // The first and the last day have fewer times.
                    *at = (*at).min(last).max(first);
                }
            },
        );
        let report = |callback: &Rc<dyn Fn(DateTime)>| {
            let (at, callback) = (self.at.clone(), callback.clone());
            move || callback(at.get())
        };
        let mut date = DatePicker::new(day)
            .format(self.date_format.clone())
            .label(self.date_label.as_str())
            .enabled(self.time.options.enabled);
        let mut time = self.time.clone();
        if let Some(today) = self.today {
            date = date.today(today);
        }
        if let Some((first, last)) = range {
            let now = self.at.get().date;
            let end = |end: DateTime, other| if now == end.date { end.time } else { other };
            date = date.range(first.date..=last.date);
            time = time.range(end(first, Time::MIN)..=end(last, Time::MAX));
        }
        if let Some(callback) = &self.on_change {
            let (day, hour) = (report(callback), report(callback));
            date = date.on_change(move |_| day());
            time = time.on_change(move |_| hour());
        }
        HStack::new((date, time))
            .spacing(style::CONTROL_GAP)
            .alignment(Alignment::Center)
    }
}

impl View for DateTimePicker {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            Box::new(view.pickers())
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        if self.range.is_some() {
            alloc::vec![&self.at]
        } else {
            // The fields follow by themselves.
            Vec::new()
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
