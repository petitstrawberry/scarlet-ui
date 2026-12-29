use super::date::days_in_month;
use super::{
    CalendarFormat, Control, ControlView, Date, Interaction, draw_label, fitting, label_width,
};
use crate::accessibility::{
    AccessibilityAction, AccessibilityActions, AccessibilityInfo, AccessibilityPart,
    AccessibilityProperties, AccessibilityRole,
};
use crate::color::{Color, ColorPalette};
use crate::element::{
    Element, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::event::KeyCode;
use crate::geometry::{Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::state::{Binding, Listenable, State, generate_state_id};
use crate::view::{View, ViewExt};
use crate::views::style;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;
use core::ops::RangeInclusive;

const CELL: Size = Size {
    width: 34.0,
    height: 30.0,
};
const HEADER: f32 = 34.0;
const WEEKDAYS: f32 = 22.0;
const WEEKS: usize = 6;
const MARK: f32 = 26.0;

/// Choose a day in a month.
///
/// The arrow keys go to other days and weeks, Page Up and Page Down to other
/// months. For a form, [`DatePicker`] takes less room.
#[derive(Clone)]
pub struct Calendar {
    options: Options,
    /// Runs when a day was chosen for good, and not only passed with the keys.
    done: Option<Rc<dyn Fn()>>,
}

#[derive(Clone)]
struct Options {
    date: State<Date>,
    range: Option<(Date, Date)>,
    today: Option<Date>,
    format: CalendarFormat,
    enabled: bool,
    on_change: Option<Rc<dyn Fn(Date)>>,
}

impl Options {
    fn new(date: Binding<Date>) -> Self {
        Self {
            date: date.into_state(),
            range: None,
            today: None,
            format: CalendarFormat::default(),
            enabled: true,
            on_change: None,
        }
    }

    fn allows(&self, date: Date) -> bool {
        (self.range).is_none_or(|(first, last)| first <= date && date <= last)
    }

    fn within(&self, date: Date) -> Date {
        match self.range {
            Some((first, last)) => date.min(last).max(first),
            None => date,
        }
    }

    fn choose(&self, date: Date) {
        if self.date.get() != date {
            self.date.set(date);
            if let Some(callback) = &self.on_change {
                callback(date);
            }
        }
    }
}

macro_rules! date_options {
    () => {
        /// The first and the last day that can be chosen.
        pub fn range(mut self, range: RangeInclusive<Date>) -> Self {
            self.options.range = Some((*range.start(), *range.end()));
            self
        }

        /// Mark this day.
        pub fn today(mut self, today: Date) -> Self {
            self.options.today = Some(today);
            self
        }

        /// What days and months are called, and where the week begins.
        pub fn format(mut self, format: CalendarFormat) -> Self {
            self.options.format = format;
            self
        }

        /// Called with the new day when the user changes it.
        pub fn on_change(mut self, callback: impl Fn(Date) + 'static) -> Self {
            self.options.on_change = Some(Rc::new(callback));
            self
        }

        pub fn enabled(mut self, enabled: bool) -> Self {
            self.options.enabled = enabled;
            self
        }
    };
}

impl Calendar {
    pub fn new(date: impl Into<Binding<Date>>) -> Self {
        Self {
            options: Options::new(date.into()),
            done: None,
        }
    }

    date_options!();
}

impl View for Calendar {
    fn create_element(&self) -> Box<dyn Element> {
        self.control_element()
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.options.date]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl ControlView for Calendar {
    type Control = CalendarControl;

    fn control(&self) -> CalendarControl {
        let date = self.options.date.get();
        CalendarControl {
            view: self.clone(),
            date,
            month: Date::first_of(date.year(), date.month()),
        }
    }

    fn enabled(&self) -> bool {
        self.options.enabled
    }
}

pub(crate) struct CalendarControl {
    view: Calendar,
    date: Date,
    /// The first day of the month on view.
    month: Date,
}

/// What can be pressed.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    Previous,
    Next,
    Day(u8),
}

impl Target {
    fn part(self) -> u32 {
        match self {
            Self::Previous => 1,
            Self::Next => 2,
            Self::Day(day) => 2 + u32::from(day),
        }
    }
}

impl CalendarControl {
    /// Free cells before the first day of the month.
    fn offset(&self) -> usize {
        let first = self.view.options.format.first_weekday;
        usize::from((self.month.weekday() + 7 - first) % 7)
    }

    fn date_of(&self, day: u8) -> Date {
        self.month.add_days(i32::from(day) - 1)
    }

    fn targets(&self) -> impl Iterator<Item = Target> + use<> {
        let days = days_in_month(self.month.year(), self.month.month());
        [Target::Previous, Target::Next]
            .into_iter()
            .chain((1..=days).map(Target::Day))
    }

    /// Where something is in the control.
    fn place(&self, target: Target) -> Rect {
        let width = 7.0 * CELL.width;
        match target {
            Target::Previous => Rect::from_xywh(width - 2.0 * CELL.width, 0.0, CELL.width, HEADER),
            Target::Next => Rect::from_xywh(width - CELL.width, 0.0, CELL.width, HEADER),
            Target::Day(day) => {
                let cell = self.offset() + usize::from(day) - 1;
                Rect::from_xywh(
                    (cell % 7) as f32 * CELL.width,
                    HEADER + WEEKDAYS + (cell / 7) as f32 * CELL.height,
                    CELL.width,
                    CELL.height,
                )
            }
        }
    }

    fn can_press(&self, target: Target) -> bool {
        let options = &self.view.options;
        match target {
            Target::Previous => (options.range).is_none_or(|(first, _)| first < self.month),
            Target::Next => {
                (options.range).is_none_or(|(_, last)| last >= self.month.add_months(1))
            }
            Target::Day(day) => options.allows(self.date_of(day)),
        }
    }

    fn press(&mut self, target: Target) -> bool {
        if !self.can_press(target) {
            return false;
        }
        match target {
            Target::Previous => self.month = self.month.add_months(-1),
            Target::Next => self.month = self.month.add_months(1),
            Target::Day(day) => {
                self.view.options.choose(self.date_of(day));
                self.done();
            }
        }
        true
    }

    fn done(&self) {
        if let Some(done) = &self.view.done {
            done();
        }
    }

    fn show(&mut self, date: Date) {
        self.month = Date::first_of(date.year(), date.month());
    }
}

impl Control for CalendarControl {
    fn measure(&mut self, _: LayoutConstraints) -> Size {
        Size::new(
            7.0 * CELL.width,
            HEADER + WEEKDAYS + WEEKS as f32 * CELL.height,
        )
    }

    fn paint(&self, ctx: &mut PaintContext, bounds: Rect, state: &Interaction) {
        let palette = ColorPalette::current();
        let format = &self.view.options.format;
        let middle = |ctx: &mut PaintContext, cell: Rect, text: &str, color: Color| {
            let x = cell.left() + (cell.size.width - label_width(text)) / 2.0;
            draw_label(ctx, x, cell.top(), cell.size.height, text, color);
        };
        let title = (format.month)(self.month.year(), self.month.month());
        let title = fitting(&title, 5.0 * CELL.width - 8.0);
        let color = state.text_color(&palette);
        draw_label(
            ctx,
            bounds.left() + 8.0,
            bounds.top(),
            HEADER,
            &title,
            color,
        );
        for column in 0..7 {
            let name = &format.weekdays[(column + usize::from(format.first_weekday)) % 7];
            let x = bounds.left() + column as f32 * CELL.width;
            let cell = Rect::from_xywh(x, bounds.top() + HEADER, CELL.width, WEEKDAYS);
            middle(ctx, cell, name, palette.text_tertiary());
        }
        for target in self.targets() {
            let cell = self.place(target);
            let at = Point::new(bounds.left() + cell.left(), bounds.top() + cell.top());
            let cell = Rect::new(at, cell.size);
            let center = cell.center();
            let enabled = state.enabled && self.can_press(target);
            let is_in = |at: Option<Point>| enabled && at.is_some_and(|at| cell.contains(at));
            let mark = Rect::from_xywh(center.x - MARK / 2.0, center.y - MARK / 2.0, MARK, MARK);
            let is_chosen = matches!(target, Target::Day(day) if self.date_of(day) == self.date);
            if is_chosen {
                let state = Interaction {
                    pressed: state.pressed.filter(|_| is_in(state.pressed)),
                    ..*state
                };
                ctx.fill_rounded_rect(mark, MARK / 2.0, state.accent(&palette));
                if state.focus_ring {
                    let ring = Rect::from_xywh(
                        mark.left() - 2.0,
                        mark.top() - 2.0,
                        MARK + 4.0,
                        MARK + 4.0,
                    );
                    style::keyboard_focus(ctx, ring, MARK / 2.0 + 2.0, None);
                }
            } else if is_in(state.hovered) || is_in(state.pressed) {
                ctx.fill_rounded_rect(mark, MARK / 2.0, state.face(&palette, cell));
            }
            let color = if enabled {
                palette.text_primary()
            } else {
                palette.text_tertiary()
            };
            let arrow = |ctx: &mut PaintContext, side: f32| {
                let at = |x: f32, y: f32| Point::new(center.x + side * x, center.y + y);
                let points = alloc::vec![at(-2.0, -4.5), at(2.5, 0.0), at(-2.0, 4.5)];
                ctx.stroke_line(points, 1.6, color);
            };
            match target {
                Target::Previous => arrow(ctx, -1.0),
                Target::Next => arrow(ctx, 1.0),
                Target::Day(day) => {
                    let color = if is_chosen {
                        Color::WHITE
                    } else if enabled && self.view.options.today == Some(self.date_of(day)) {
                        palette.primary()
                    } else {
                        color
                    };
                    middle(ctx, cell, &alloc::format!("{day}"), color);
                }
            }
        }
    }

    fn activate(&mut self, at: Option<Point>) {
        let Some(at) = at else {
            // The keys have chosen already.
            self.done();
            return;
        };
        let target = self
            .targets()
            .find(|target| self.place(*target).contains(at));
        if let Some(target) = target {
            self.press(target);
        }
    }

    fn key(&mut self, key: KeyCode) -> bool {
        let date = self.view.options.date.get();
        let next = match key {
            KeyCode::Left => date.add_days(-1),
            KeyCode::Right => date.add_days(1),
            KeyCode::Up => date.add_days(-7),
            KeyCode::Down => date.add_days(7),
            KeyCode::PageUp => date.add_months(-1),
            KeyCode::PageDown => date.add_months(1),
            KeyCode::Home => Date::first_of(date.year(), date.month()),
            KeyCode::End => Date::first_of(date.year(), date.month())
                .add_months(1)
                .add_days(-1),
            _ => return false,
        };
        let next = self.view.options.within(next);
        self.show(next);
        self.view.options.choose(next);
        true
    }

    fn accessibility(&self) -> AccessibilityInfo {
        let format = &self.view.options.format;
        let title = (format.month)(self.month.year(), self.month.month());
        let mut info = AccessibilityInfo::from(
            AccessibilityProperties::new(AccessibilityRole::Group)
                .label(title)
                .value((format.date)(self.date)),
        );
        info.parts = (self.targets())
            .map(|target| {
                let label = match target {
                    Target::Previous => format.previous.clone(),
                    Target::Next => format.next.clone(),
                    Target::Day(day) => (format.date)(self.date_of(day)),
                };
                let mut properties = AccessibilityProperties::new(AccessibilityRole::Button)
                    .label(label)
                    .disabled(!self.can_press(target))
                    .actions(AccessibilityActions::ACTIVATE);
                if let Target::Day(day) = target {
                    properties.selected = Some(self.date_of(day) == self.date);
                }
                AccessibilityPart::new(target.part(), self.place(target), properties)
            })
            .collect();
        info
    }

    fn act(&mut self, part: u32, action: &AccessibilityAction) -> bool {
        let target = self.targets().find(|target| target.part() == part);
        *action == AccessibilityAction::Activate && target.is_some_and(|target| self.press(target))
    }

    fn replace(&mut self, new: Self) -> bool {
        // Stay at the month that was turned to, until another day is chosen.
        if new.date != self.date {
            self.month = new.month;
        }
        let same_look = {
            let (old, new) = (&self.view.options, &new.view.options);
            old.range == new.range
                && old.today == new.today
                && old.format.first_weekday == new.format.first_weekday
                && old.format.weekdays == new.format.weekdays
                && (old.format.month)(self.month.year(), self.month.month())
                    == (new.format.month)(self.month.year(), self.month.month())
        };
        let changed = self.date != new.date || !same_look;
        self.date = new.date;
        self.view = new.view;
        changed
    }
}

/// Shows a day and opens a [`Calendar`] to choose another one.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let due = State::new(StateId::new(1), Date::new(2028, 2, 29).unwrap());
/// let view = DatePicker::new(due).format(CalendarFormat::japanese());
/// ```
#[derive(Clone)]
pub struct DatePicker {
    options: Options,
    label: String,
    is_open: State<bool>,
}

impl DatePicker {
    pub fn new(date: impl Into<Binding<Date>>) -> Self {
        Self {
            options: Options::new(date.into()),
            label: String::new(),
            is_open: State::new(generate_state_id(), false),
        }
    }

    date_options!();

    /// What the day is for, for assistive technology. It is not shown.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    fn calendar(&self) -> impl View + Clone + use<> {
        let is_open = self.is_open.clone();
        let calendar = Calendar {
            options: self.options.clone(),
            done: Some(Rc::new(move || is_open.set(false))),
        };
        calendar.padding(8.0)
    }
}

impl View for DatePicker {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| DatePickerRenderObject {
                is_open: view.is_open.clone(),
                size: Size::ZERO,
            },
            |object, view| {
                // Stay open when the picker is described anew.
                if object.is_open.get() {
                    view.is_open.set(true);
                }
                object.is_open = view.is_open.clone();
                UpdateResult::NoChange
            },
            |view| {
                let picker = view.clone();
                alloc::vec![Box::new(
                    DateField(view.clone())
                        .popover(view.is_open.clone(), move || picker.calendar()),
                )]
            },
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct DatePickerRenderObject {
    is_open: State<bool>,
    size: Size,
}

impl ElementRenderObject for DatePickerRenderObject {
    fn layout(&mut self, _: LayoutConstraints) -> Size {
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        self.size = (children.first_mut()).map_or(Size::ZERO, |child| child.layout(constraints));
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The part of a [`DatePicker`] that is always there.
#[derive(Clone)]
struct DateField(DatePicker);

impl View for DateField {
    fn create_element(&self) -> Box<dyn Element> {
        self.control_element()
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.0.options.date]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl ControlView for DateField {
    type Control = DateFieldControl;

    fn control(&self) -> DateFieldControl {
        let options = &self.0.options;
        DateFieldControl {
            text: (options.format.date)(options.date.get()),
            view: self.0.clone(),
        }
    }

    fn enabled(&self) -> bool {
        self.0.options.enabled
    }
}

struct DateFieldControl {
    view: DatePicker,
    text: String,
}

const FIELD_PADDING: f32 = 10.0;
const FIELD_ICON: f32 = 13.0;

impl Control for DateFieldControl {
    fn measure(&mut self, constraints: LayoutConstraints) -> Size {
        let content = label_width(&self.text) + style::CONTROL_GAP + FIELD_ICON;
        let width = (content + 2.0 * FIELD_PADDING).max(constraints.min_width);
        Size::new(width.min(constraints.max_width), style::control_height())
    }

    fn paint(&self, ctx: &mut PaintContext, bounds: Rect, state: &Interaction) {
        let palette = ColorPalette::current();
        let radius = style::metrics().control_radius;
        ctx.fill_rounded_rect(bounds, radius, state.face(&palette, bounds));
        let edge = palette.text_primary().with_opacity(0.14);
        ctx.stroke_rounded_rect(bounds, radius, 1.0, edge);
        let icon = Rect::from_xywh(
            bounds.right() - FIELD_PADDING - FIELD_ICON,
            bounds.center().y - FIELD_ICON / 2.0,
            FIELD_ICON,
            FIELD_ICON,
        );
        let x = bounds.left() + FIELD_PADDING;
        let text = fitting(&self.text, icon.left() - style::CONTROL_GAP - x);
        let height = bounds.size.height;
        draw_label(
            ctx,
            x,
            bounds.top(),
            height,
            &text,
            state.text_color(&palette),
        );
        let color = if state.enabled {
            palette.text_secondary()
        } else {
            palette.text_tertiary()
        };
        ctx.stroke_rounded_rect(icon, 2.5, 1.3, color);
        let line = |y: f32, from: f32, to: f32| {
            let y = icon.top() + y;
            (
                Point::new(icon.left() + from, y),
                Point::new(icon.left() + to, y),
            )
        };
        let (from, to) = line(4.5, 0.0, FIELD_ICON);
        ctx.draw_line(from, to, 1.3, color);
        let (from, to) = line(8.5, 3.5, FIELD_ICON - 3.5);
        ctx.draw_line(from, to, 1.6, color);
        if state.focus_ring {
            style::keyboard_focus(ctx, bounds, radius, None);
        }
    }

    fn activate(&mut self, _at: Option<Point>) {
        self.view.is_open.set(true);
    }

    fn key(&mut self, key: KeyCode) -> bool {
        let options = &self.view.options;
        let days = match key {
            KeyCode::Up => 1,
            KeyCode::Down => -1,
            _ => return false,
        };
        options.choose(options.within(options.date.get().add_days(days)));
        true
    }

    fn accessibility(&self) -> AccessibilityInfo {
        let actions = AccessibilityActions::ACTIVATE;
        AccessibilityProperties::new(AccessibilityRole::Button)
            .label(self.view.label.as_str())
            .value(self.text.as_str())
            .actions(actions)
            .into()
    }

    fn replace(&mut self, new: Self) -> bool {
        let changed = self.text != new.text;
        self.text = new.text;
        self.view = new.view;
        changed
    }
}
