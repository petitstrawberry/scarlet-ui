use super::field::{self, PopupRenderObject};
use super::hsv::{Hsv, from_hex, is_near, to_hex};
use super::{Control, ControlView, Interaction};
use crate::accessibility::{
    AccessibilityAction, AccessibilityActions, AccessibilityInfo, AccessibilityPart,
    AccessibilityProperties, AccessibilityRange, AccessibilityRole,
};
use crate::color::{Color, ColorPalette};
use crate::element::{Element, LayoutConstraints, RenderElement};
use crate::event::{GesturePhase, KeyCode, TouchDragAxis};
use crate::geometry::{Affine, Alignment, EdgeInsets, Offset, Point, Rect, Size};
use crate::input_environment::{InteractionMode, current_input_environment};
use crate::renderer::PaintContext;
use crate::state::{Binding, Listenable, State, generate_state_id};
use crate::view::{View, ViewExt};
use crate::views::number_field::NumberText;
use crate::views::{HStack, TextField, VStack, style};
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;

const WIDTH: f32 = 228.0;
const AREA_HEIGHT: f32 = 140.0;
const BAR: f32 = 14.0;
const THUMB: f32 = 18.0;
const SWATCH: f32 = 22.0;
const WELL_WIDTH: f32 = 46.0;

/// Shows a color and opens an area, bars, a field and presets to choose
/// another one.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let ink = State::new(StateId::new(1), Color::BLACK);
/// let view = ColorPicker::new(ink)
///     .label("Ink")
///     .opacity(true)
///     .preset("Black", Color::BLACK)
///     .preset("Red", Color::rgb(0xD9, 0x3A, 0x32));
/// ```
#[derive(Clone)]
pub struct ColorPicker {
    options: Options,
    presets: Vec<(String, Color)>,
    label: String,
    is_open: State<bool>,
}

/// What everything in the picker works with.
#[derive(Clone)]
struct Options {
    color: State<Color>,
    /// The color as it was chosen. White has no hue, but the picker stays at
    /// the one that it was at.
    chosen: State<Hsv>,
    opacity: bool,
    names: [String; 5],
    enabled: bool,
    on_change: Option<Rc<dyn Fn(Color)>>,
}

impl Options {
    fn hsv(&self) -> Hsv {
        let (color, chosen) = (self.color.get(), self.chosen.get());
        if is_near(chosen.color(), color) {
            chosen
        } else {
            Hsv::new(color, chosen)
        }
    }

    fn choose(&self, mut hsv: Hsv) {
        if !self.opacity {
            hsv.alpha = self.color.get().a;
        }
        if self.chosen.get() != hsv {
            self.chosen.set(hsv);
        }
        self.set(hsv.color());
    }

    fn set(&self, color: Color) {
        if !is_near(self.color.get(), color) {
            self.color.set(color);
            if let Some(callback) = &self.on_change {
                callback(color);
            }
        }
    }
}

impl ColorPicker {
    pub fn new(color: impl Into<Binding<Color>>) -> Self {
        let color = color.into().into_state();
        let red = Hsv {
            hue: 0.0,
            saturation: 1.0,
            brightness: 1.0,
            alpha: 1.0,
        };
        Self {
            options: Options {
                chosen: State::new(generate_state_id(), Hsv::new(color.get(), red)),
                color,
                opacity: false,
                names: ["Hue", "Saturation", "Brightness", "Opacity", "Hex"].map(String::from),
                enabled: true,
                on_change: None,
            },
            presets: Vec::new(),
            label: String::new(),
            is_open: State::new(generate_state_id(), false),
        }
    }

    /// Let the opacity be chosen too. Otherwise it stays as it is.
    pub fn opacity(mut self, opacity: bool) -> Self {
        self.options.opacity = opacity;
        self
    }

    /// Offer a color below the others. Assistive technology says its name.
    pub fn preset(mut self, name: impl Into<String>, color: Color) -> Self {
        self.presets.push((name.into(), color));
        self
    }

    /// Offer more colors, each with its name.
    pub fn presets<S: Into<String>>(
        mut self,
        presets: impl IntoIterator<Item = (S, Color)>,
    ) -> Self {
        let presets = presets.into_iter();
        self.presets
            .extend(presets.map(|(name, color)| (name.into(), color)));
        self
    }

    /// What the color is for, for assistive technology. It is not shown.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// What assistive technology calls the hue, the saturation, the brightness,
    /// the opacity and the field for a hexadecimal number.
    pub fn names(mut self, names: [&str; 5]) -> Self {
        self.options.names = names.map(String::from);
        self
    }

    /// Called with the new color when the user changes it, also again and again
    /// during a drag.
    pub fn on_change(mut self, callback: impl Fn(Color) + 'static) -> Self {
        self.options.on_change = Some(Rc::new(callback));
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.options.enabled = enabled;
        self
    }

    fn panel(&self) -> impl View + Clone + use<> {
        let options = &self.options;
        let bar = |channel| Bar {
            options: options.clone(),
            channel,
        };
        let state = State::new(generate_state_id(), String::new());
        let hex = TextField::new(state)
            .number(Rc::new(Hex(options.clone())))
            .enabled(options.enabled)
            .frame_width(WIDTH - WELL_WIDTH - style::CONTROL_GAP)
            .accessibility_label(options.names[4].as_str());
        let presets = (!self.presets.is_empty()).then(|| Presets(self.clone()));
        VStack::new((
            Area(options.clone()),
            VStack::new((
                bar(Channel::Hue),
                options.opacity.then(|| bar(Channel::Opacity)),
            ))
            .spacing(if is_touch() { 0.0 } else { 8.0 }),
            HStack::new((Preview(options.clone()).accessibility_hidden(true), hex))
                .spacing(style::CONTROL_GAP),
            presets,
        ))
        .alignment(Alignment::Leading)
        .spacing(10.0)
        .padding(12.0)
    }
}

impl View for ColorPicker {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| PopupRenderObject::new(&view.is_open, view.options.chosen.clone()),
            |object, view| {
                // The hue of gray stays too.
                view.options.chosen.set(object.kept.get());
                object.kept = view.options.chosen.clone();
                object.follow(&view.is_open)
            },
            |view| {
                let picker = view.clone();
                let well = Well(view.clone()).popover(view.is_open.clone(), move || picker.panel());
                alloc::vec![Box::new(well)]
            },
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The hexadecimal number of the color, as the text of a field.
struct Hex(Options);

impl NumberText for Hex {
    fn text(&self) -> String {
        to_hex(self.0.color.get(), self.0.opacity)
    }

    fn edit(&self, text: &str) {
        // Three digits are a color too, but often the start of six.
        let digits = text.trim().trim_start_matches(['#', '＃']);
        if digits.chars().count() >= 6 {
            self.commit(text);
        }
    }

    fn commit(&self, text: &str) {
        if let Some(mut color) = from_hex(text) {
            if !self.0.opacity {
                color.a = self.0.color.get().a;
            }
            self.0.set(color);
        }
    }

    fn step(&self, _up: bool) {}

    fn listenable(&self) -> &dyn Listenable {
        &self.0.color
    }
}

/// A view of a control that shows the color.
macro_rules! color_view {
    ($view:ident, $options:expr, $control:ident) => {
        impl View for $view {
            fn create_element(&self) -> Box<dyn Element> {
                self.control_element()
            }

            fn listenables(&self) -> Vec<&dyn Listenable> {
                let options: fn(&$view) -> &Options = $options;
                let options = options(self);
                alloc::vec![&options.color, &options.chosen]
            }

            fn as_any(&self) -> &dyn Any {
                self
            }
        }

        impl ControlView for $view {
            type Control = $control;

            fn control(&self) -> $control {
                $control::new(self)
            }

            fn enabled(&self) -> bool {
                let options: fn(&$view) -> &Options = $options;
                options(self).enabled
            }
        }
    };
}

/// The part of a [`ColorPicker`] that is always there.
#[derive(Clone)]
struct Well(ColorPicker);
color_view!(Well, |view| &view.0.options, WellControl);

struct WellControl {
    view: ColorPicker,
    color: Color,
}

impl WellControl {
    fn new(view: &Well) -> Self {
        Self {
            color: view.0.options.color.get(),
            view: view.0.clone(),
        }
    }
}

impl Control for WellControl {
    fn measure(&mut self, _: LayoutConstraints) -> Size {
        let height = style::touch_target(style::control_height());
        Size::new(WELL_WIDTH, height)
    }

    fn paint(&self, ctx: &mut PaintContext, bounds: Rect, state: &Interaction) {
        let palette = ColorPalette::current();
        let bounds = field::face(bounds);
        let radius = style::metrics().control_radius;
        field::paint_face(ctx, bounds, radius, state, &palette);
        let inner = Rect::from_xywh(
            bounds.left() + 4.0,
            bounds.top() + 4.0,
            bounds.size.width - 8.0,
            bounds.size.height - 8.0,
        );
        paint_swatch(ctx, inner, radius - 4.0, self.color, state.enabled);
        if state.focus_ring {
            style::keyboard_focus(ctx, bounds, radius, None);
        }
    }

    fn activate(&mut self, _at: Option<Point>) {
        self.view.is_open.set(true);
    }

    fn accessibility(&self) -> AccessibilityInfo {
        AccessibilityProperties::new(AccessibilityRole::Button)
            .label(self.view.label.as_str())
            .value(to_hex(self.color, true))
            .actions(AccessibilityActions::ACTIVATE)
            .into()
    }

    fn replace(&mut self, new: Self) -> bool {
        let changed = self.color != new.color;
        *self = new;
        changed
    }
}

/// The color next to its number, larger than under a thumb.
#[derive(Clone)]
struct Preview(Options);

impl View for Preview {
    fn create_element(&self) -> Box<dyn Element> {
        self.control_element()
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.0.color]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl ControlView for Preview {
    type Control = PreviewControl;

    fn control(&self) -> PreviewControl {
        PreviewControl(self.0.color.get())
    }

    /// There is nothing to do here, so neither pointer nor keys come.
    fn enabled(&self) -> bool {
        false
    }
}

struct PreviewControl(Color);

impl Control for PreviewControl {
    fn measure(&mut self, _: LayoutConstraints) -> Size {
        Size::new(WELL_WIDTH, style::control_height())
    }

    fn paint(&self, ctx: &mut PaintContext, bounds: Rect, _: &Interaction) {
        let radius = style::metrics().control_radius;
        paint_swatch(ctx, bounds, radius, self.0, true);
    }

    fn activate(&mut self, _at: Option<Point>) {}

    fn accessibility(&self) -> AccessibilityInfo {
        AccessibilityProperties::new(AccessibilityRole::Group).into()
    }

    fn replace(&mut self, new: Self) -> bool {
        core::mem::replace(&mut self.0, new.0) != new.0
    }
}

fn is_touch() -> bool {
    current_input_environment().interaction_mode() == InteractionMode::Touch
}

/// A step of the arrow keys.
const STEP: f32 = 0.01;

/// Saturation to the right and brightness upwards.
#[derive(Clone)]
struct Area(Options);
color_view!(Area, |view| &view.0, AreaControl);

struct AreaControl {
    options: Options,
    hsv: Hsv,
    size: Size,
}

impl AreaControl {
    fn new(view: &Area) -> Self {
        Self {
            options: view.0.clone(),
            hsv: view.0.hsv(),
            size: Size::ZERO,
        }
    }

    fn choose_at(&self, at: Point) {
        self.choose(
            at.x / self.size.width.max(1.0),
            1.0 - at.y / self.size.height.max(1.0),
        );
    }

    fn choose(&self, saturation: f32, brightness: f32) {
        self.options.choose(Hsv {
            saturation: saturation.clamp(0.0, 1.0),
            brightness: brightness.clamp(0.0, 1.0),
            ..self.options.hsv()
        });
    }
}

impl Control for AreaControl {
    fn measure(&mut self, _: LayoutConstraints) -> Size {
        self.size = Size::new(WIDTH, AREA_HEIGHT);
        self.size
    }

    fn paint(&self, ctx: &mut PaintContext, bounds: Rect, state: &Interaction) {
        let radius = 8.0;
        let palette = ColorPalette::current();
        ctx.push_rounded_clip(bounds, radius);
        ctx.fill_rect(bounds, Hsv::pure(self.hsv.hue));
        let white = Color::WHITE;
        paint_across(ctx, bounds, &[white, white.with_opacity(0.0)]);
        let black = Color::BLACK;
        paint_down(ctx, bounds, &[black.with_opacity(0.0), black]);
        fade_disabled(ctx, bounds, state, &palette);
        ctx.pop_clip();
        paint_edge(ctx, bounds, radius, &palette);
        let center = Point::new(
            bounds.left() + self.hsv.saturation * bounds.size.width,
            bounds.top() + (1.0 - self.hsv.brightness) * bounds.size.height,
        );
        let color = self.hsv.color().with_opacity(1.0);
        paint_thumb(ctx, center, color, state);
    }

    fn outsets(&self) -> EdgeInsets {
        THUMB_OUTSETS
    }

    fn gives_way(&self) -> bool {
        true
    }

    fn activate(&mut self, at: Option<Point>) {
        if let Some(at) = at {
            self.choose_at(at);
        }
    }

    fn drag_axis(&self, _: Point) -> Option<TouchDragAxis> {
        Some(TouchDragAxis::Both)
    }

    fn drag(&mut self, at: Point, phase: GesturePhase) {
        if phase != GesturePhase::Cancelled {
            self.choose_at(at);
        }
    }

    fn key(&mut self, key: KeyCode) -> bool {
        let Hsv {
            saturation,
            brightness,
            ..
        } = self.options.hsv();
        match key {
            KeyCode::Left => self.choose(saturation - STEP, brightness),
            KeyCode::Right => self.choose(saturation + STEP, brightness),
            KeyCode::Up => self.choose(saturation, brightness + STEP),
            KeyCode::Down => self.choose(saturation, brightness - STEP),
            _ => return false,
        }
        true
    }

    fn accessibility(&self) -> AccessibilityInfo {
        let mut info =
            AccessibilityInfo::from(AccessibilityProperties::new(AccessibilityRole::Group));
        let bounds = Rect::new(Point::ZERO, self.size);
        let part = |id: u32, value: f32| {
            let name = self.options.names[id as usize].as_str();
            AccessibilityPart::new(id, bounds, percent(name, value))
        };
        info.parts = alloc::vec![part(1, self.hsv.saturation), part(2, self.hsv.brightness)];
        info.focused_part = Some(1);
        info
    }

    fn act(&mut self, part: u32, action: &AccessibilityAction) -> bool {
        let hsv = self.options.hsv();
        let (mut saturation, mut brightness) = (hsv.saturation, hsv.brightness);
        let value = if part == 2 {
            &mut brightness
        } else {
            &mut saturation
        };
        let Some(wanted) = adjusted(*value, action) else {
            return false;
        };
        *value = wanted;
        self.choose(saturation, brightness);
        true
    }

    fn replace(&mut self, new: Self) -> bool {
        let changed = self.hsv != new.hsv;
        self.hsv = new.hsv;
        self.options = new.options;
        changed
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Channel {
    Hue,
    Opacity,
}

#[derive(Clone)]
struct Bar {
    options: Options,
    channel: Channel,
}
color_view!(Bar, |view| &view.options, BarControl);

struct BarControl {
    view: Bar,
    hsv: Hsv,
    size: Size,
}

impl BarControl {
    fn new(view: &Bar) -> Self {
        Self {
            view: view.clone(),
            hsv: view.options.hsv(),
            size: Size::ZERO,
        }
    }

    fn value_of(&self, hsv: Hsv) -> f32 {
        match self.view.channel {
            Channel::Hue => hsv.hue,
            Channel::Opacity => hsv.alpha,
        }
    }

    /// The value now, which can be ahead of what is shown.
    fn value(&self) -> f32 {
        self.value_of(self.view.options.hsv())
    }

    fn choose(&self, value: f32) {
        let mut hsv = self.view.options.hsv();
        let value = value.clamp(0.0, 1.0);
        match self.view.channel {
            Channel::Hue => hsv.hue = value,
            Channel::Opacity => hsv.alpha = value,
        }
        self.view.options.choose(hsv);
    }

    fn choose_at(&self, at: Point) {
        // The thumb stays within the bar.
        self.choose((at.x - THUMB / 2.0) / (self.size.width - THUMB).max(1.0));
    }
}

impl Control for BarControl {
    fn measure(&mut self, _: LayoutConstraints) -> Size {
        self.size = Size::new(WIDTH, style::touch_target(THUMB));
        self.size
    }

    fn paint(&self, ctx: &mut PaintContext, bounds: Rect, state: &Interaction) {
        let palette = ColorPalette::current();
        let bar = Rect::from_xywh(
            bounds.left(),
            bounds.center().y - BAR / 2.0,
            bounds.size.width,
            BAR,
        );
        let room = bar.size.width - THUMB;
        let middle = Rect::from_xywh(bar.left() + THUMB / 2.0, bar.top(), room, BAR);
        ctx.push_rounded_clip(bar, BAR / 2.0);
        let thumb = match self.view.channel {
            Channel::Hue => {
                ctx.fill_rect(bar, Hsv::pure(0.0));
                let colors: [Color; 7] = core::array::from_fn(|at| Hsv::pure(at as f32 / 6.0));
                paint_across(ctx, middle, &colors);
                Hsv::pure(self.hsv.hue)
            }
            Channel::Opacity => {
                let color = self.hsv.color().with_opacity(1.0);
                paint_checkers(ctx, bar);
                let end = Rect::from_xywh(middle.right(), bar.top(), THUMB / 2.0, BAR);
                ctx.fill_rect(end, color);
                paint_across(ctx, middle, &[color.with_opacity(0.0), color]);
                let below = Color::gray(1.0 - 0.1);
                color.with_opacity(self.hsv.alpha).blend_over(below)
            }
        };
        fade_disabled(ctx, bar, state, &palette);
        ctx.pop_clip();
        paint_edge(ctx, bar, BAR / 2.0, &palette);
        let center = Point::new(
            middle.left() + self.value_of(self.hsv) * room,
            bar.center().y,
        );
        paint_thumb(ctx, center, thumb, state);
    }

    fn outsets(&self) -> EdgeInsets {
        THUMB_OUTSETS
    }

    fn gives_way(&self) -> bool {
        true
    }

    fn activate(&mut self, at: Option<Point>) {
        if let Some(at) = at {
            self.choose_at(at);
        }
    }

    fn drag_axis(&self, _: Point) -> Option<TouchDragAxis> {
        Some(TouchDragAxis::Horizontal)
    }

    fn drag(&mut self, at: Point, phase: GesturePhase) {
        if phase != GesturePhase::Cancelled {
            self.choose_at(at);
        }
    }

    fn key(&mut self, key: KeyCode) -> bool {
        let value = match key {
            KeyCode::Left | KeyCode::Down => self.value() - STEP,
            KeyCode::Right | KeyCode::Up => self.value() + STEP,
            KeyCode::PageDown => self.value() - 10.0 * STEP,
            KeyCode::PageUp => self.value() + 10.0 * STEP,
            KeyCode::Home => 0.0,
            KeyCode::End => 1.0,
            _ => return false,
        };
        self.choose(value);
        true
    }

    fn accessibility(&self) -> AccessibilityInfo {
        let names = &self.view.options.names;
        match self.view.channel {
            Channel::Hue => {
                let mut hue = percent(&names[0], self.hsv.hue);
                hue.value = alloc::format!("{}°", libm::roundf(self.hsv.hue * 360.0));
                hue.into()
            }
            Channel::Opacity => percent(&names[3], self.hsv.alpha).into(),
        }
    }

    fn act(&mut self, _part: u32, action: &AccessibilityAction) -> bool {
        let value = adjusted(self.value(), action);
        if let Some(value) = value {
            self.choose(value);
        }
        value.is_some()
    }

    fn replace(&mut self, new: Self) -> bool {
        let (old, hsv) = (self.hsv, new.hsv);
        let changed = match self.view.channel {
            // The other parts do not show here.
            Channel::Hue => old.hue != hsv.hue,
            Channel::Opacity => old != hsv,
        };
        self.view = new.view;
        self.hsv = hsv;
        changed
    }
}

/// The colors that the application offers.
#[derive(Clone)]
struct Presets(ColorPicker);
color_view!(Presets, |view| &view.0.options, PresetsControl);

struct PresetsControl {
    view: ColorPicker,
    color: Color,
    /// The one that the keys choose.
    active: usize,
}

impl PresetsControl {
    fn new(view: &Presets) -> Self {
        let color = view.0.options.color.get();
        let chosen = (view.0.presets.iter()).position(|(_, preset)| is_near(*preset, color));
        Self {
            view: view.0.clone(),
            color,
            active: chosen.unwrap_or(0),
        }
    }

    /// Columns, and the width and the height of the room for each color.
    fn cells(&self) -> (usize, f32, f32) {
        let height = style::touch_target(SWATCH + 6.0);
        let columns = ((WIDTH + height - SWATCH) / height) as usize;
        // From one edge to the other.
        let width = (WIDTH - SWATCH) / (columns as f32 - 1.0);
        (columns, width, height)
    }

    fn place(&self, index: usize) -> Rect {
        let (columns, width, height) = self.cells();
        let (column, row) = (index % columns, index / columns);
        let x = column as f32 * width - (width - SWATCH) / 2.0;
        Rect::from_xywh(x, row as f32 * height, width, height)
    }

    fn at(&self, at: Point) -> Option<usize> {
        (0..self.view.presets.len()).find(|index| self.place(*index).contains(at))
    }

    fn choose(&mut self, index: usize) {
        if let Some((_, color)) = self.view.presets.get(index) {
            self.active = index;
            let mut color = *color;
            let options = &self.view.options;
            if !options.opacity {
                color.a = options.color.get().a;
            }
            options.set(color);
        }
    }

    fn is_chosen(&self, color: Color) -> bool {
        let alpha = if self.view.options.opacity {
            color.a
        } else {
            self.color.a
        };
        is_near(color.with_opacity(alpha), self.color)
    }
}

impl Control for PresetsControl {
    fn measure(&mut self, _: LayoutConstraints) -> Size {
        let (columns, _, height) = self.cells();
        let rows = self.view.presets.len().div_ceil(columns);
        Size::new(WIDTH, rows as f32 * height)
    }

    fn paint(&self, ctx: &mut PaintContext, bounds: Rect, state: &Interaction) {
        let palette = ColorPalette::current();
        let hovered = state.hovered.filter(|_| state.enabled);
        let hovered = hovered.and_then(|at| self.at(at));
        for (index, (_, color)) in self.view.presets.iter().enumerate() {
            let place = self.place(index);
            let center = Point::new(
                bounds.left() + place.center().x,
                bounds.top() + place.center().y,
            );
            let around = |size: f32| {
                let half = size / 2.0;
                Rect::from_xywh(center.x - half, center.y - half, size, size)
            };
            let swatch = around(SWATCH - 2.0);
            paint_swatch(ctx, swatch, swatch.size.width / 2.0, *color, state.enabled);
            let ring = if self.is_chosen(*color) {
                Some(state.accent(&palette))
            } else {
                let faint = palette.text_primary().with_opacity(0.3);
                (hovered == Some(index)).then_some(faint)
            };
            if let Some(ring) = ring {
                let rect = around(SWATCH + 3.0);
                ctx.stroke_rounded_rect(rect, rect.size.width / 2.0, 2.0, ring);
            }
            if state.focus_ring && index == self.active {
                let rect = around(SWATCH + 4.0);
                style::keyboard_focus(ctx, rect, rect.size.width / 2.0, None);
            }
        }
    }

    fn outsets(&self) -> EdgeInsets {
        EdgeInsets::all(6.0)
    }

    fn activate(&mut self, at: Option<Point>) {
        let index = match at {
            Some(at) => self.at(at),
            None => Some(self.active),
        };
        if let Some(index) = index {
            self.choose(index);
        }
    }

    fn key(&mut self, key: KeyCode) -> bool {
        let last = self.view.presets.len() - 1;
        let (columns, ..) = self.cells();
        let next = match key {
            KeyCode::Left => self.active.saturating_sub(1),
            KeyCode::Right => self.active + 1,
            KeyCode::Up => self.active.checked_sub(columns).unwrap_or(self.active),
            KeyCode::Down if self.active + columns > last => self.active,
            KeyCode::Down => self.active + columns,
            KeyCode::Home => 0,
            KeyCode::End => last,
            _ => return false,
        };
        self.active = next.min(last);
        true
    }

    fn accessibility(&self) -> AccessibilityInfo {
        let mut info =
            AccessibilityInfo::from(AccessibilityProperties::new(AccessibilityRole::Group));
        info.parts = (self.view.presets.iter().enumerate())
            .map(|(index, (name, color))| {
                let mut properties = AccessibilityProperties::new(AccessibilityRole::RadioButton)
                    .label(name.as_str())
                    .actions(AccessibilityActions::ACTIVATE);
                properties.toggled = Some(self.is_chosen(*color));
                AccessibilityPart::new(index as u32 + 1, self.place(index), properties)
            })
            .collect();
        info.focused_part = Some(self.active as u32 + 1);
        info
    }

    fn act(&mut self, part: u32, action: &AccessibilityAction) -> bool {
        let is_known = part > 0 && part as usize <= self.view.presets.len();
        if *action != AccessibilityAction::Activate || !is_known {
            return false;
        }
        self.choose(part as usize - 1);
        true
    }

    fn replace(&mut self, new: Self) -> bool {
        let changed = self.color != new.color || self.view.presets != new.view.presets;
        self.active = self.active.min(new.view.presets.len().saturating_sub(1));
        self.view = new.view;
        self.color = new.color;
        changed
    }
}

fn percent(name: &str, value: f32) -> AccessibilityProperties {
    let percent = libm::roundf(value * 100.0);
    let actions = AccessibilityActions::ADJUST.union(AccessibilityActions::SET_VALUE);
    let mut properties = AccessibilityProperties::new(AccessibilityRole::Slider)
        .label(name)
        .value(alloc::format!("{percent}%"))
        .actions(actions);
    properties.range = Some(AccessibilityRange {
        value,
        min: 0.0,
        max: 1.0,
        step: STEP,
    });
    properties
}

fn adjusted(value: f32, action: &AccessibilityAction) -> Option<f32> {
    match action {
        AccessibilityAction::Increment => Some(value + STEP),
        AccessibilityAction::Decrement => Some(value - STEP),
        AccessibilityAction::SetValue(value) if value.is_finite() => Some(*value),
        _ => None,
    }
}

/// The ring and the shadow of a thumb at the edge.
const THUMB_OUTSETS: EdgeInsets = EdgeInsets {
    top: 16.0,
    right: 16.0,
    bottom: 16.0,
    left: 16.0,
};

fn paint_thumb(ctx: &mut PaintContext, center: Point, color: Color, state: &Interaction) {
    // It grows while it is held, by as much as the thumb of a slider.
    let radius = THUMB / 2.0 + 2.5 * state.give;
    let side = 2.0 * radius;
    let rect = Rect::from_xywh(center.x - radius, center.y - radius, side, side);
    let shadow = Color::BLACK.with_opacity(0.3);
    ctx.draw_rounded_rect_shadow(rect, radius, Offset::new(0.0, 1.0), 3.0, 0.0, shadow);
    ctx.fill_circle(center, radius, Color::WHITE);
    ctx.fill_circle(center, radius - 3.0, color);
    if state.focus_ring {
        style::keyboard_focus(ctx, rect, radius, None);
    }
}

/// An edge, so that a color like the one behind it has an end.
fn paint_edge(ctx: &mut PaintContext, rect: Rect, radius: f32, palette: &ColorPalette) {
    let edge = palette.text_primary().with_opacity(0.16);
    ctx.stroke_rounded_rect(rect, radius, 1.0, edge);
}

fn fade_disabled(ctx: &mut PaintContext, rect: Rect, state: &Interaction, palette: &ColorPalette) {
    if !state.enabled {
        let surface = style::surface_color(palette, style::SurfaceRole::Section);
        ctx.fill_rect(rect, surface.with_opacity(0.6));
    }
}

fn paint_swatch(ctx: &mut PaintContext, rect: Rect, radius: f32, color: Color, enabled: bool) {
    let palette = ColorPalette::current();
    if color.a < 1.0 {
        ctx.push_rounded_clip(rect, radius);
        paint_checkers(ctx, rect);
        ctx.fill_rect(rect, color);
        ctx.pop_clip();
    } else {
        ctx.fill_rounded_rect(rect, radius, color);
    }
    if !enabled {
        let surface = style::surface_color(&palette, style::SurfaceRole::Section);
        ctx.fill_rounded_rect(rect, radius, surface.with_opacity(0.6));
    }
    paint_edge(ctx, rect, radius, &palette);
}

/// What shows through a color that is not opaque. Light in both color schemes,
/// as paper is.
fn paint_checkers(ctx: &mut PaintContext, rect: Rect) {
    const SIDE: f32 = 5.0;
    ctx.fill_rect(rect, Color::WHITE);
    let columns = libm::ceilf(rect.size.width / SIDE) as i32;
    let rows = libm::ceilf(rect.size.height / SIDE) as i32;
    for row in 0..rows {
        for column in ((row % 2)..columns).step_by(2) {
            let (x, y) = (column as f32 * SIDE, row as f32 * SIDE);
            let width = SIDE.min(rect.size.width - x);
            let height = SIDE.min(rect.size.height - y);
            let square = Rect::from_xywh(rect.left() + x, rect.top() + y, width, height);
            ctx.fill_rect(square, Color::gray(0.8));
        }
    }
}

/// Go from one color to the next, from the left to the right.
fn paint_across(ctx: &mut PaintContext, rect: Rect, colors: &[Color]) {
    // Gradients go down, so this is one that is turned.
    let (center, size) = (rect.center(), rect.size);
    let upright = Rect::from_xywh(
        center.x - size.height / 2.0,
        center.y - size.width / 2.0,
        size.height,
        size.width,
    );
    paint_turned(ctx, upright, colors, -90.0);
}

/// Go from one color to the next, downwards.
fn paint_down(ctx: &mut PaintContext, rect: Rect, colors: &[Color]) {
    paint_turned(ctx, rect, colors, 0.0);
}

/// A gradient within a transform has a color for every pixel. Others can have
/// steps, which show in something this large.
fn paint_turned(ctx: &mut PaintContext, rect: Rect, colors: &[Color], degrees: f32) {
    let mut turned = PaintContext::new();
    let part = rect.size.height / (colors.len() - 1) as f32;
    let strip = |top: f32, height: f32| {
        Rect::from_xywh(rect.left(), rect.top() + top, rect.size.width, height)
    };
    // Below soft edges that meet, nothing else should show through. These come
    // first, so that they are not seen themselves.
    for (index, color) in colors.iter().enumerate().skip(1).take(colors.len() - 2) {
        turned.fill_rect(strip(index as f32 * part - 1.0, 2.0), *color);
    }
    for (index, pair) in colors.windows(2).enumerate() {
        let top = index as f32 * part;
        turned.fill_vertical_gradient_rounded_rect(strip(top, part), 0.0, pair[0], pair[1]);
    }
    let turn = Affine::scale_rotate(1.0, 1.0, degrees, rect.center());
    ctx.draw_transformed(turn, turned.into_display_list());
}
