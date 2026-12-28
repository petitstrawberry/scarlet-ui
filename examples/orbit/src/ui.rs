//! The controls: glass panels that float over the live scene.

use crate::{
    catalog::{BODIES, BodyId, EARTH, SUN},
    compare::Comparison,
    model::{Cargo, Command, Model, ROWS_IN_PALETTE, Star, Stop, Voyage, WINDOW, spring, state},
    scene::Scene as Space,
    textures,
    widgets::{HudView, INK, LiveHud, Meter, Tracked, dim, grouped, paint_date, paint_overlay, paint_telemetry, text_width},
};
use scarlet_ui::{
    PlatformWindow, SgfxCanvas, SgfxCanvasFrame, SgfxCanvasHandle, WindowContext,
    event::{GesturePhase, KeyCode, TouchGesture, TouchPhase},
    hstack,
    prelude::*,
    vstack,
};
use scarlet_ui_macros::View;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{Arc, LazyLock},
    time::Duration,
};

const SCARLET: Color = Color::rgb_f32(1.0, 0.27, 0.27);
const MARGIN: f32 = 18.0;
const HEADER: f32 = 11.0;
const HEADER_HEIGHT: f32 = 46.0;
const TOP: f32 = HEADER + HEADER_HEIGHT + 10.0;
const BAR_WIDTH: f32 = 298.0;
const INFO_WIDTH: f32 = 344.0;
const PLAN_WIDTH: f32 = 264.0;
const DOCK_HEIGHT: f32 = 78.0;
const TIME_HEIGHT: f32 = 96.0;

static PORTRAITS: LazyLock<Vec<Image>> = LazyLock::new(textures::portraits);
static MARK: LazyLock<Image> = LazyLock::new(|| Image::from_bytes(include_bytes!("../assets/mark.svg")));

type AnyView = Box<dyn View>;

fn any(view: impl View) -> AnyView {
    Box::new(view)
}

/// The color of the body that is shown, for everything inside its panel.
struct Accent;

impl EnvironmentKey for Accent {
    type Value = Color;
    fn default_value() -> Color {
        SCARLET
    }
}

/// A text with links that can be read on dark glass.
fn story(markdown: &str, link: Color) -> RichText {
    RichText::from_spans(RichText::markdown(markdown).spans().iter().cloned().map(|span| {
        if span.link_address().is_some() { span.color(link) } else { span }
    }))
}

pub fn portrait(body: BodyId, side: f32) -> impl View + Clone {
    PORTRAITS[body].clone().frame(side, side)
}

/// Dark glass that bends the planets behind its rim.
pub fn glass<V: View + Clone>(content: V, radius: f32) -> impl View + Clone {
    content
        .surface_style(
            SurfaceStyle::bubble_glass()
                .material(GlassMaterial::new(26.0, Color::rgba_f32(0.055, 0.065, 0.115, 0.52)))
                .elevation(ElevationRole::Floating),
        )
        .corner_radius(radius)
}

/// What the window, menus, alerts and controls look like in front of space.
fn night() -> ColorPalette {
    ColorPalette::dark()
        .with(SystemColor::Surface, Color::rgb(20, 23, 38))
        .with(SystemColor::Text, INK)
        .with(SystemColor::WindowTitlebarBackground, Color::rgb(9, 10, 18))
        .with(SystemColor::WindowTitlebarTextActive, INK)
        .with(SystemColor::WindowTitlebarBorder, Color::rgb(26, 29, 44))
        .with(SystemColor::WindowBorder, Color::rgb(48, 52, 72))
}

fn plate<V: View + Clone>(content: V, color: Color, radius: f32) -> impl View + Clone {
    Surface::new(content, SurfaceRole::Section).fill(color).bordered(false).corner_radius(radius)
}

/// A bar with a part of it filled.
fn progress(width: f32, height: f32, fill: AnyView) -> impl View + Clone {
    ZStack::new(vec![any(plate(Spacer::new().frame(width, height), dim(0.12), height * 0.5)), fill])
        .alignment(Alignment::Leading)
        .frame(width, height)
}

/// One row of a panel, which slides in when its turn has come.
fn rise(view: impl View + Clone, row: usize, rows: usize) -> impl View + Clone {
    let here = row < rows;
    view.offset(if here { 0.0 } else { -34.0 }, 0.0)
        .opacity(if here { 1.0 } else { 0.0 })
        .animation(spring(680, 0.74), here)
}

/// A round or pill-shaped button that grows under the pointer.
pub fn pill(
    model: &Model,
    id: &'static str,
    label: &str,
    icon: Option<Icon>,
    size: Size,
    fill: Color,
    ink: Color,
    action: impl Fn() + Clone + 'static,
) -> impl View + Clone {
    let hot = model.hot.get() == Some(id);
    let (enter, leave) = (model.hot.clone(), model.hot.clone());
    let mut parts: Vec<AnyView> = Vec::new();
    if let Some(icon) = icon {
        parts.push(any(IconView::new(icon).size(IconSize::Medium).color(ink)));
    }
    if size.width > size.height * 1.4 {
        parts.push(any(Text::new(label).font_size(13.0).weight(FontWeight::Semibold).color(ink)));
    }
    HStack::new(parts)
        .spacing(7.0)
        .frame(size.width, size.height)
        .background(if hot { fill.lighten(0.16).with_opacity((fill.a + 0.12).min(1.0)) } else { fill })
        .clip_radius(size.height * 0.5)
        .scale_effect(if hot { 1.07 } else { 1.0 })
        .animation(spring(420, 0.55), hot)
        .on_click(action)
        .on_hover(move || enter.set(Some(id)))
        .on_exit(move || {
            if leave.get() == Some(id) {
                leave.set(None);
            }
        })
        .accessibility_label(label)
        .accessibility_role(AccessibilityRole::Button)
}

// ---------------------------------------------------------------- top bar

#[derive(View, Clone)]
#[view(body = content)]
struct TopBar {
    model: Model,
    hot: State<Option<&'static str>>,
    options: State<bool>,
}

impl TopBar {
    /// Only the mark where the name has no room.
    fn wordmark(named: bool) -> impl View + Clone {
        hstack! {
            MARK.clone().frame(34.0, 34.0),
            named.then(|| Tracked { text: "ORBIT".into(), size: 17.0, tracking: 5.0, color: INK }),
        }
        .spacing(10.0)
    }

    fn content(&self) -> impl View + Clone + 'static {
        let icon = |id, label, icon, command| {
            let model = self.model.clone();
            pill(&self.model, id, label, Some(icon), Size::new(34.0, 34.0), dim(0.07), INK, move || {
                model.run(command)
            })
            .help(label)
        };
        let (search, options) = (self.model.clone(), self.options.clone());
        let model = self.model.clone();
        let buttons = hstack! {
            pill(&self.model, "search", "Find", Some(Icon::Search), Size::new(86.0, 34.0), dim(0.07), INK, move || search.open_palette(true))
                .keyboard_shortcut(Shortcut::primary('k'))
                .help("Go anywhere, with ⌘K or Ctrl+K"),
            icon("tour", "Launch the grand tour", Icon::Rocket, Command::GrandTour),
            icon("table", "Compare all bodies", Icon::Table, Command::Compare),
            pill(&self.model, "options", "View options", Some(Icon::Adjustments), Size::new(34.0, 34.0), dim(0.07), INK, move || options.set(true))
                .popover(self.options.clone(), move || Options::new(&model))
                .popover_edge(Edge::Bottom)
                .presentation_label("View options"),
            icon("cinema", "Hide the controls", Icon::EyeOff, Command::Cinema),
            pill(&self.model, "nova", "Trigger a supernova", Some(Icon::Sun), Size::new(34.0, 34.0), Color::rgba_f32(1.0, 0.30, 0.24, 0.30), Color::rgb_f32(1.0, 0.80, 0.70), {
                let model = self.model.clone();
                move || model.run(Command::Supernova)
            })
            .help("Do not press"),
        }
        .spacing(6.0)
        .padding(6.0);
        glass(buttons, 23.0)
    }
}

#[derive(View, Clone)]
#[view(body = content)]
struct Options {
    #[view(untracked)]
    layers: State<crate::world::Layers>,
    glass: State<usize>,
}

impl Options {
    fn new(model: &Model) -> Self {
        Self { layers: model.layers.clone(), glass: model.glass.clone() }
    }
    fn content(&self) -> impl View + Clone + 'static {
        let row = |label: &str, value: Binding<bool>| {
            hstack! {
                Text::new(label).text_style(TextStyle::Callout),
                Spacer::new(),
                Toggle::new(value).accessibility_label(label),
            }
            .frame_width(232.0)
        };
        vstack! {
            Text::new("View").text_style(TextStyle::Headline),
            row("Orbits", self.layers.bind(|layers| &mut layers.orbits)),
            row("Names", self.layers.bind(|layers| &mut layers.labels)),
            row("Asteroid belt", self.layers.bind(|layers| &mut layers.asteroids)),
            row("Camera drift", self.layers.bind(|layers| &mut layers.drift)),
            row("Frame telemetry", self.layers.bind(|layers| &mut layers.telemetry)),
            Divider::new().frame(232.0, 1.0),
            hstack! {
                Text::new("Glass").text_style(TextStyle::Callout),
                Spacer::new(),
                Select::new(vec!["Tint".into(), "Frosted".into(), "Refractive".into()], self.glass.clone())
                    .width(132.0)
                    .on_change(|index| set_glass_quality([
                        GlassQuality::TintOnly, GlassQuality::Frosted, GlassQuality::Refractive,
                    ][index.min(2)])),
            }
            .frame_width(232.0),
        }
        .spacing(12.0)
        .alignment(Alignment::Leading)
        .padding(16.0)
    }
}

// ------------------------------------------------------- panel about a body

#[derive(View, Clone)]
#[view(body = content)]
struct InfoPanel {
    model: Model,
    selected: State<Option<BodyId>>,
    rows: State<usize>,
    hot: State<Option<&'static str>>,
    #[view(untracked)]
    width: f32,
    /// Without the facts, where there is little room.
    #[view(untracked)]
    compact: bool,
    /// Whether there is a flight plan to add to.
    #[view(untracked)]
    planned: bool,
}

impl InfoPanel {
    fn content(&self) -> impl View + Clone + 'static {
        let cards: Vec<_> = self
            .selected
            .get()
            .into_iter()
            .map(|body| {
                let away = Transition::offset(-self.width * 0.35, 0.0)
                    .combined(Transition::opacity())
                    .combined(Transition::scale(0.90));
                let from = Transition::offset(-self.width - 40.0, 0.0).combined(Transition::opacity());
                self.card(body)
                    .environment::<Accent>(BODIES[body].color())
                    .transition(Transition::asymmetric(from, away))
                    .key(body)
            })
            .collect();
        ZStack::new(cards).alignment(Alignment::TopLeading)
    }

    fn card(&self, id: BodyId) -> impl View + Clone + 'static + use<> {
        let body = &BODIES[id];
        let rows = self.rows.get();
        let accent = body.color();
        let inner = self.width - 44.0;
        let compact = self.compact;
        let follow = self.model.clone();
        let mut parts: Vec<AnyView> = vec![
            any(rise(Tracked::caps(body.kind, accent), 0, rows)),
            any(rise(
                Text::new(body.name)
                    .font_size(if compact { 32.0 } else { 46.0 })
                    .weight(FontWeight::Bold)
                    .color(INK),
                1,
                rows,
            )),
            any(rise(
                story(body.story, accent.lighten(0.25))
                    .font_size(13.5)
                    .color(dim(0.80))
                    .line_limit(Some(6))
                    .on_link(move |address| follow.follow(address))
                    .frame_width(inner)
                    .content_alignment(Alignment::TopLeading),
                2,
                rows,
            )),
        ];
        let heat = (body.temperature_c + 230.0) / 720.0;
        let warm = Color::rgb_f32(0.45 + 0.55 * heat.clamp(0.0, 1.0), 0.62, 1.0 - 0.65 * heat.clamp(0.0, 1.0));
        let light = if id == SUN { BODIES[EARTH].light_minutes() } else { body.light_minutes() };
        parts.push(any(rise(
            hstack! {
                Self::gauge("Gravity", Meter::gauge(body.gravity, 2, "g", body.gravity.sqrt() / 1.7, accent)),
                Self::gauge("Surface", Meter::gauge(body.temperature_c, 0, "°C", heat, warm)),
                Self::gauge(if id == SUN { "To Earth" } else { "Sunlight" }, Meter::gauge(light, 1, "min", (light / 250.0).sqrt(), Color::rgb_f32(1.0, 0.82, 0.42))),
            }
            .spacing((inner - 3.0 * 88.0) * 0.5),
            3,
            rows,
        )));
        if !compact {
            let column = (inner - 16.0) * 0.5;
            let fact = |label: &str, value: f32, decimals: usize, unit: &'static str| {
                vstack! {
                    Tracked::caps(label, dim(0.48)),
                    Meter::number(value, decimals, unit, column),
                }
                .spacing(3.0)
                .alignment(Alignment::Leading)
            };
            let (year, unit) = if id == SUN {
                // Around the middle of the galaxy.
                (230.0, "million years")
            } else if body.year_days > 1000.0 {
                (body.year_days / 365.25, "years")
            } else {
                (body.year_days, "days")
            };
            let (day, day_unit) = if body.day_hours > 100.0 {
                (body.day_hours / 24.0, "days")
            } else {
                (body.day_hours, "hours")
            };
            parts.push(any(rise(
                hstack! {
                    fact("Diameter", body.diameter_km, 0, "km"),
                    fact("Moons", body.moons as f32, 0, ""),
                }
                .spacing(16.0),
                4,
                rows,
            )));
            parts.push(any(rise(
                hstack! {
                    fact("Length of day", day, 1, day_unit),
                    fact("Length of year", year, if id == SUN { 0 } else { 1 }, unit),
                }
                .spacing(16.0),
                5,
                rows,
            )));
            parts.push(any(rise(self.scale_bar(id, inner, rows > 6), 6, rows)));
        }
        let (add, compare) = (self.model.clone(), self.model.clone());
        let half = (inner - 10.0) * 0.5;
        let add = self.planned.then(|| {
            pill(&self.model, "add", "Add to plan", Some(Icon::Plus), Size::new(half, 38.0), accent.with_opacity(0.92), Color::rgb_f32(0.06, 0.06, 0.10), move || add.add_stop(id))
        });
        let rest = if self.planned { half } else { inner };
        parts.push(any(rise(
            hstack! {
                add,
                pill(&self.model, "compare", "Compare", Some(Icon::Table), Size::new(rest, 38.0), dim(0.10), INK, move || compare.run(Command::Compare)),
            }
            .spacing(10.0),
            7,
            rows,
        )));
        let model = self.model.clone();
        glass(
            VStack::new(parts)
                .spacing(if compact { 10.0 } else { 17.0 })
                .alignment(Alignment::Leading)
                .padding_insets(EdgeInsets::new(22.0, 22.0, 22.0, 22.0))
                .frame_width(self.width)
                .content_alignment(Alignment::TopLeading)
                .on_geometry_change(|geometry| geometry.size().height, move |height| model.measured(compact, height)),
            28.0,
        )
    }

    fn gauge(label: &str, meter: Meter) -> impl View + Clone + use<> {
        vstack! { meter, Tracked::caps(label, dim(0.48)) }.spacing(0.0).frame_width(88.0)
    }

    /// Compares the diameter with that of the Earth.
    fn scale_bar(&self, id: BodyId, width: f32, grown: bool) -> impl View + Clone + 'static + use<> {
        let ratio = BODIES[id].diameter_km / 12_756.0;
        // Every tenfold size is a third of the bar, or only the Sun would show.
        let part = ((ratio.log10() + 0.8) / 2.9).clamp(0.05, 1.0);
        let text = if ratio >= 10.0 { grouped(ratio, 0) } else { grouped(ratio, 2) };
        vstack! {
            hstack! {
                Tracked::caps("Size", dim(0.48)),
                Spacer::new(),
                Text::new(format!("{text} × Earth")).font_size(11.0).color(dim(0.7)),
            }
            .frame_width(width),
            progress(width, 6.0, any(ScaleFill { part: if grown { part * width } else { 6.0 } })),
        }
        .spacing(7.0)
        .alignment(Alignment::Leading)
    }
}

/// Reads its color from the environment that the panel sets.
#[derive(View, Clone)]
#[view(body = content)]
struct ScaleFill {
    part: f32,
}

impl ScaleFill {
    fn content(&self) -> impl View + Clone + use<> {
        Spacer::new()
            .frame(self.part, 6.0)
            .background(Accent::current())
            .clip_radius(3.0)
            .animation(spring(1300, 0.60), self.part.to_bits())
    }
}

// -------------------------------------------------------------------- dock

#[derive(View, Clone)]
#[view(body = content)]
struct Dock {
    model: Model,
    pointer: State<Option<f32>>,
    selected: State<Option<BodyId>>,
    #[view(untracked)]
    slot: f32,
    #[view(untracked)]
    planned: bool,
}

impl Dock {
    const PADDING: f32 = 14.0;

    fn width(slot: f32) -> f32 {
        slot * BODIES.len() as f32 + Self::PADDING * 2.0
    }

    fn content(&self) -> impl View + Clone + 'static {
        let pointer = self.pointer.get();
        let items: Vec<_> = (0..BODIES.len()).map(|body| self.item(body, pointer).key(body)).collect();
        let (enter, leave) = (self.pointer.clone(), self.pointer.clone());
        let width = Self::width(self.slot);
        let shelf = glass(Spacer::new().frame(width, DOCK_HEIGHT - 14.0), 32.0);
        ZStack::new((
            shelf,
            HStack::new(items)
                .spacing(0.0)
                .alignment(Alignment::Bottom)
                .padding_insets(EdgeInsets::new(Self::PADDING, 0.0, Self::PADDING, 6.0)),
        ))
        .alignment(Alignment::Bottom)
        .frame(width, DOCK_HEIGHT)
        .on_mouse_move(move |x, _| enter.set(Some(x as f32)))
        .on_exit(move || leave.set(None))
    }

    fn item(&self, body: BodyId, pointer: Option<f32>) -> impl View + Clone + 'static + use<> {
        // Grows with the nearness of the pointer to its place at rest.
        let center = Self::PADDING + (body as f32 + 0.5) * self.slot;
        let near = pointer.map_or(0.0, |x| (-((x - center) / (self.slot * 1.15)).powi(2)).exp());
        let near = (near * 24.0).round() / 24.0;
        let selected = self.selected.get() == Some(body);
        let side = self.slot * if body == 6 { 0.92 } else { 0.68 };
        let (go, fly, plan) = (self.model.clone(), self.model.clone(), self.model.clone());
        let article = format!("https://en.wikipedia.org/wiki/{}", if body == 1 { "Mercury_(planet)" } else { BODIES[body].name });
        let mut menu = vec![
            MenuItemContent::new(format!("Fly to {}", BODIES[body].name)).callback(move || fly.run(Command::Visit(body))),
        ];
        if self.planned {
            menu.push(MenuItemContent::new("Add to flight plan").callback(move || plan.add_stop(body)));
        }
        menu.push(MenuItemContent::separator());
        menu.push(MenuItemContent::new("Read on Wikipedia").callback(move || {
            let _ = open_url(&article);
        }));
        vstack! {
            portrait(body, side)
                .frame(self.slot, self.slot * 0.86)
                .scale_effect(1.0 + 0.62 * near)
                .anchor(Alignment::Bottom)
                .offset(0.0, -9.0 * near),
            Spacer::new()
                .frame(if selected { 18.0 } else { 4.0 }, 4.0)
                .background(if selected { BODIES[body].color() } else { dim(0.25) })
                .clip_radius(2.0),
        }
        .spacing(4.0)
        .animation(spring(380, 0.66), ((near * 24.0) as i32, selected))
        .on_click(move || go.run(Command::Visit(body)))
        .draggable(Cargo { body, stop: None })
        .drag_preview(move || portrait(body, 64.0))
        .context_menu(Menu::new(menu))
        .help(BODIES[body].name)
        .accessibility_label(BODIES[body].name)
        .accessibility_role(AccessibilityRole::Button)
    }
}

// ------------------------------------------------------------- flight plan

#[derive(View, Clone)]
#[view(body = content)]
struct FlightPlan {
    model: Model,
    route: State<Vec<Stop>>,
    voyage: State<Voyage>,
    dragged: State<Option<u32>>,
    targeted: State<bool>,
    hot: State<Option<&'static str>>,
    #[view(untracked)]
    height: f32,
}

impl FlightPlan {
    const ROW: f32 = 46.0;
    const INNER: f32 = PLAN_WIDTH - 28.0;

    fn row(&self, index: usize, stop: Stop, from: Option<BodyId>) -> impl View + Clone + 'static + use<> {
        let body = &BODIES[stop.body];
        let now = matches!(self.voyage.get(), Voyage::Leg { index: at, .. } if at == index);
        let visited = matches!(self.voyage.get(), Voyage::Leg { index: at, .. } if at > index);
        let detail = match from {
            None => "Departure".into(),
            Some(from) => format!("+ {} AU", grouped((BODIES[from].au - body.au).abs(), 2)),
        };
        let (remove, enter, drag) = (self.model.clone(), self.model.clone(), self.dragged.clone());
        let id = stop.id;
        let mark = if visited { Icon::Check } else { Icon::X };
        hstack! {
            portrait(stop.body, if stop.body == 6 { 40.0 } else { 30.0 }).frame(40.0, 34.0),
            vstack! {
                Text::new(body.name).font_size(14.0).weight(FontWeight::Semibold).color(INK),
                Text::new(detail).font_size(11.0).color(dim(0.55)),
            }
            .spacing(1.0)
            .alignment(Alignment::Leading),
            Spacer::new(),
            IconView::new(mark).size(IconSize::Small).color(dim(0.55))
                .frame(26.0, 26.0)
                .on_click(move || if !visited { remove.remove_stop(id) })
                .accessibility_label(format!("Remove {}", body.name))
                .accessibility_role(AccessibilityRole::Button),
        }
        .spacing(8.0)
        .padding_insets(EdgeInsets::new(6.0, 0.0, 6.0, 0.0))
        .frame(Self::INNER, Self::ROW)
        .background(if now { body.color().with_opacity(0.34) } else { dim(0.07) })
        .clip_radius(15.0)
        .opacity(if self.dragged.get() == Some(id) { 0.30 } else { 1.0 })
        .animation(spring(500, 0.8), now)
        .draggable(Cargo { body: stop.body, stop: Some(id) })
        .on_drag(move |active| drag.set(active.then_some(id)))
        .drop_destination(|_: Cargo, _| {})
        .accepts(|cargo| cargo.stop.is_some())
        .on_enter(move |cargo: &Cargo| {
            if let Some(moved) = cargo.stop.filter(|moved| *moved != id) {
                enter.move_stop(moved, id);
            }
        })
        .transition(Transition::asymmetric(
            Transition::offset(90.0, 0.0).combined(Transition::opacity()).combined(Transition::scale(0.7)),
            Transition::opacity().combined(Transition::scale(0.5)),
        ))
        .key(u64::from(id))
    }

    fn content(&self) -> impl View + Clone + 'static {
        let route = self.route.get();
        let targeted = self.targeted.get();
        let rows: Vec<_> = route
            .iter()
            .enumerate()
            .map(|(i, stop)| self.row(i, *stop, i.checked_sub(1).map(|i| route[i].body)))
            .collect();
        let list_height = self.height - 170.0;
        let empty = route.is_empty().then(|| {
            vstack! {
                IconView::new(Icon::Rocket).size(IconSize::Large).color(dim(if targeted { 0.95 } else { 0.40 })),
                Text::new("Drag planets here").font_size(13.0).color(dim(0.70)),
                Text::new("then launch").font_size(11.0).color(dim(0.45)),
            }
            .spacing(6.0)
            .frame(Self::INNER, list_height.min(150.0))
            .border_rounded(dim(if targeted { 0.75 } else { 0.18 }), 1.5, 18.0)
            .transition(Transition::opacity().combined(Transition::scale(0.9)))
        });
        let list = ScrollView::new(
            vstack! { empty, VStack::new(rows).spacing(6.0) }.spacing(0.0).frame_width(Self::INNER),
        )
        .vertical()
        .scrollbar_color(dim(0.35))
        .frame(Self::INNER, list_height);
        let (launch, clear, take, aim) =
            (self.model.clone(), self.model.clone(), self.model.clone(), self.targeted.clone());
        let ready = !route.is_empty();
        let distance = self.model.distance();
        let idle = self.voyage.get() == Voyage::Idle;
        let done = match self.voyage.get() {
            Voyage::Leg { index, arrived } => (index as f32 + if arrived { 1.0 } else { 0.5 }) / route.len().max(1) as f32,
            _ => 0.0,
        };
        let button = if idle {
            any(pill(&self.model, "launch", "Launch", Some(Icon::Rocket), Size::new(Self::INNER, 42.0),
                SCARLET.with_opacity(if ready { 0.95 } else { 0.25 }), dim(if ready { 1.0 } else { 0.5 }),
                move || launch.launch()))
        } else {
            let (next, half) = (self.model.clone(), (Self::INNER - 8.0) * 0.5);
            any(hstack! {
                pill(&self.model, "abort", "Leave", Some(Icon::X), Size::new(half, 42.0), dim(0.14), INK, move || launch.abort()),
                pill(&self.model, "launch", "Next", Some(Icon::PlayerPlay), Size::new(half, 42.0), SCARLET.with_opacity(0.95), INK, move || next.next_leg()),
            }
            .spacing(8.0))
        };
        let body = vstack! {
            hstack! {
                Tracked::caps("Flight plan", dim(0.60)),
                Spacer::new(),
                (ready && idle).then(|| {
                    Text::new("Clear").font_size(12.0).color(dim(0.60))
                        .on_click(move || clear.clear_route())
                        .transition(Transition::opacity())
                }),
            }
            .frame(Self::INNER, 18.0),
            list,
            progress(Self::INNER, 3.0, any(Spacer::new()
                .frame((Self::INNER * done).max(0.1), 3.0)
                .background(SCARLET)
                .clip_radius(1.5)
                .animation(spring(900, 0.9), done.to_bits()))),
            hstack! {
                Meter { size: 24.0, frame: Size::new(150.0, 32.0), ..Meter::number(distance, 2, "AU", 150.0) },
                Spacer::new(),
                Text::new(match route.len() { 1 => "1 stop".into(), n => format!("{n} stops") })
                    .font_size(12.0).color(dim(0.55)),
            }
            .frame_width(Self::INNER),
            HStack::new(vec![button]),
        }
        .spacing(11.0)
        .padding(14.0)
        .frame(PLAN_WIDTH, self.height)
        .content_alignment(Alignment::Top);
        glass(body, 28.0)
            .scale_effect(if targeted { 1.035 } else { 1.0 })
            .animation(spring(420, 0.55), targeted)
            .drop_destination(move |cargo: Cargo, _| {
                if cargo.stop.is_none() {
                    take.add_stop(cargo.body);
                }
            })
            .accepts(|cargo| cargo.stop.is_none())
            .on_targeted(move |on| aim.set(on))
    }
}

// -------------------------------------------------------------------- time

#[derive(View, Clone)]
#[view(body = content)]
struct TimeBar {
    model: Model,
    paused: State<bool>,
    hot: State<Option<&'static str>>,
}

impl TimeBar {
    fn content(&self) -> impl View + Clone + 'static {
        let (toggle, change) = (self.model.clone(), self.model.clone());
        let icon = if self.paused.get() { Icon::PlayerPlay } else { Icon::PlayerPause };
        let body = vstack! {
            hstack! {
                pill(&self.model, "pause", "Stop or resume time", Some(icon), Size::new(38.0, 38.0), dim(0.12), INK, move || toggle.toggle_time()),
                HudView { hud: LiveHud(self.model.hud.clone()), size: Size::new(150.0, 36.0), paint: paint_date },
                Spacer::new(),
            }
            .spacing(12.0)
            .frame_width(PLAN_WIDTH - 32.0),
            Slider::new(self.model.speed.clone())
                .on_change(move |_| change.apply_speed())
                .accessibility_label("Speed of time")
                .frame(PLAN_WIDTH - 32.0, 22.0),
        }
        .spacing(8.0);
        glass(body.frame(PLAN_WIDTH, TIME_HEIGHT), 26.0)
    }
}

// --------------------------------------------------------- words, countdown

#[derive(View, Clone)]
#[view(body = content)]
struct Words {
    model: Model,
    banner: State<Option<crate::model::Banner>>,
    star: State<Star>,
    hot: State<Option<&'static str>>,
    size: State<Size>,
}

impl Words {
    fn letters(&self, banner: &crate::model::Banner, width: f32) -> impl View + Clone + 'static + use<> {
        let count = banner.title.chars().count().max(1) as f32;
        // Large, but never wider than the window.
        let natural = text_width(&banner.title, 100.0) / 100.0 + count * 0.16;
        let size = (width * 0.80 / natural).min(116.0);
        let letters: Vec<AnyView> = banner
            .title
            .chars()
            .enumerate()
            .map(|(i, letter)| {
                let here = i < banner.letters && !banner.leaving;
                let (y, turn, scale) = match (banner.leaving, here) {
                    (_, true) => (0.0, 0.0, 1.0),
                    (true, _) => (-46.0, 0.0, 1.12),
                    _ => (size * 0.75, if i % 2 == 0 { -24.0 } else { 24.0 }, 0.45),
                };
                let motion = if banner.leaving { Animation::ease_in(Duration::from_millis(420)) } else { spring(1000, 0.52) };
                any(Text::new(letter.to_string())
                    .font_size(size)
                    .weight(FontWeight::Bold)
                    .color(INK)
                    .padding_insets(EdgeInsets::new(size * 0.05, 0.0, size * 0.05, 0.0))
                    .rotation_effect(turn)
                    .scale_effect(scale)
                    .offset(0.0, y)
                    .opacity(if here { 1.0 } else { 0.0 })
                    .animation(motion, (here, banner.leaving)))
            })
            .collect();
        let settled = banner.letters as f32 > count && !banner.leaving;
        vstack! {
            HStack::new(letters).spacing(0.0),
            Spacer::new()
                .frame(if settled { 120.0 } else { 0.1 }, 3.0)
                .background(banner.color)
                .clip_radius(1.5)
                .animation(spring(900, 0.7), settled),
            Tracked { text: banner.subtitle.clone(), size: 14.0, tracking: 1.4, color: dim(0.86) }
                .opacity(if settled { 1.0 } else { 0.0 })
                .offset(0.0, if settled { 0.0 } else { 14.0 })
                .animation(spring(800, 0.8), settled),
        }
        .spacing(14.0)
    }

    fn content(&self) -> impl View + Clone + 'static {
        let size = self.size.get();
        let banner = self.banner.get().map(|banner| self.letters(&banner, size.width));
        let model = self.model.clone();
        let rewind = (self.star.get() == Star::Gone).then(|| {
            vstack! {
                Text::new("Well. That happened.").font_size(26.0).weight(FontWeight::Semibold).color(INK),
                glass(
                    pill(&self.model, "rewind", "Rewind the universe", Some(Icon::ArrowBackUp), Size::new(236.0, 50.0),
                        dim(0.10), INK, move || model.rewind())
                        .keyboard_shortcut(Shortcut::DEFAULT_ACTION),
                    25.0,
                ),
            }
            .spacing(18.0)
            .transition(Transition::offset(0.0, 60.0).combined(Transition::opacity()).combined(Transition::scale(0.8)))
        });
        ZStack::new((banner, rewind)).frame(size.width, 260.0)
    }
}

/// Lets the pointer through to whatever is below, except where a view answers it.
fn floating(view: impl View + Clone, x: f32, y: f32) -> impl View + Clone {
    view.offset(x, y)
}

// --------------------------------------------------------- command palette

#[derive(View, Clone)]
#[view(body = content)]
struct Palette {
    model: Model,
    open: State<bool>,
    query: State<String>,
    cursor: State<usize>,
    size: State<Size>,
}

impl Palette {
    const WIDTH: f32 = 520.0;
    const ROW: f32 = 48.0;

    fn row(&self, index: usize, command: Command) -> impl View + Clone + 'static + use<> {
        let chosen = self.cursor.get() == index;
        let (run, hover) = (self.model.clone(), self.cursor.clone());
        let picture = match command {
            Command::Visit(body) => any(portrait(body, if body == 6 { 38.0 } else { 28.0 })),
            _ => any(IconView::new(command.icon()).size(IconSize::Medium).color(dim(0.85))),
        };
        HStack::new(vec![
            any(HStack::new(vec![picture]).frame(38.0, 34.0)),
            any(Text::new(command.title()).font_size(15.0).weight(FontWeight::Medium).color(INK)),
            any(Spacer::new()),
            any(Text::new(command.detail()).font_size(12.0).color(dim(0.52))),
        ])
        .spacing(12.0)
        .padding_insets(EdgeInsets::new(10.0, 0.0, 16.0, 0.0))
        .frame(Self::WIDTH - 20.0, Self::ROW)
        .background(dim(if chosen { 0.16 } else { 0.0 }))
        .clip_radius(14.0)
        .animation(Animation::ease_out(Duration::from_millis(120)), chosen)
        .on_mouse_move(move |_, _| {
            if hover.get() != index {
                hover.set(index);
            }
        })
        .on_click(move || run.run(command))
        .accessibility_label(command.title())
        .accessibility_role(AccessibilityRole::Button)
        .transition(Transition::opacity().combined(Transition::scale(0.94)))
        .key(command.title())
    }

    fn content(&self) -> impl View + Clone + 'static {
        let size = self.size.get();
        let shown = self.open.get().then(|| {
            let commands = self.model.matches();
            let count = commands.len();
            let rows: Vec<_> = commands.into_iter().enumerate().map(|(i, c)| self.row(i, c)).collect();
            let nothing = (count == 0).then(|| {
                Text::new("Nothing out there by that name").font_size(14.0).color(dim(0.6)).frame(Self::WIDTH - 20.0, Self::ROW)
            });
            let (submit, reset, keys, close) =
                (self.model.clone(), self.cursor.clone(), self.model.clone(), self.model.clone());
            let query = self.query.clone();
            // Any other text puts the best match first again.
            let query = query.bind_map(|text| text.clone(), move |text, next| {
                if *text != next {
                    reset.set(0);
                }
                *text = next;
            });
            let clear = Color::rgba_f32(1.0, 1.0, 1.0, 0.0);
            let field = hstack! {
                IconView::new(Icon::Search).size(IconSize::Medium).color(dim(0.7)),
                TextField::new(query)
                    .placeholder("Where to?")
                    .autofocus(true)
                    .on_submit(move || submit.run_selected())
                    .font_size(20.0)
                    .background_color(clear)
                    .border_color(clear)
                    .focused_border_color(clear)
                    .text_color(INK)
                    .selection_color(SCARLET.with_opacity(0.5))
                    .placeholder_color(dim(0.40))
                    .frame(Self::WIDTH - 86.0, 40.0),
            }
            .spacing(10.0)
            .frame(Self::WIDTH, 58.0);
            let height = 58.0 + 12.0 + Self::ROW * ROWS_IN_PALETTE as f32;
            let panel = glass(
                vstack! {
                    field,
                    Spacer::new().frame(Self::WIDTH, 1.0).background(dim(0.12)),
                    VStack::new(rows).spacing(0.0),
                    nothing,
                }
                .spacing(5.0)
                .frame(Self::WIDTH, height)
                .content_alignment(Alignment::Top),
                26.0,
            )
            .on_event_capture(move |event| match event {
                Event::Keyboard(KeyEvent::Pressed { keycode, .. }) => match keycode {
                    KeyCode::Up => {
                        keys.move_cursor(-1);
                        true
                    }
                    KeyCode::Down | KeyCode::Tab => {
                        keys.move_cursor(1);
                        true
                    }
                    KeyCode::Escape => {
                        keys.open_palette(false);
                        true
                    }
                    _ => false,
                },
                _ => false,
            });
            ZStack::new((
                Spacer::new()
                    .frame(size.width, size.height)
                    .background(Color::rgba_f32(0.0, 0.0, 0.02, 0.45))
                    .on_click(move || close.open_palette(false))
                    .accessibility_hidden(true),
                panel,
            ))
            .frame(size.width, size.height)
            .transition(Transition::opacity().combined(Transition::scale(1.06)))
            .key("palette")
        });
        shown
    }
}

// ------------------------------------------------------------------ window

#[derive(Clone, Default)]
struct Pointer {
    last: Rc<Cell<Option<(i32, i32)>>>,
    travel: Rc<Cell<i32>>,
    pinch: Rc<Cell<f32>>,
    /// The event on its way to the scene has been over a control.
    claimed: Rc<Cell<bool>>,
}

impl Pointer {
    /// Keep the pointer from moving the camera through a control. The events
    /// are only marked: whoever takes a press gets the release as well, and
    /// the buttons inside would never see it.
    fn claim(&self, view: impl View + Clone) -> impl View + Clone {
        let claimed = self.claimed.clone();
        view.on_event(move |event| {
            claimed.set(true);
            matches!(event, Event::Mouse(MouseEvent::Wheel { .. }))
        })
    }
}

/// The meshes and textures, which belong to the thread that draws.
#[derive(Clone)]
struct Stage {
    canvas: SgfxCanvasHandle,
    scene: Rc<RefCell<Space>>,
    frame: State<Arc<SgfxCanvasFrame>>,
}

#[derive(View, Clone)]
#[view(body = content)]
pub struct Orbit {
    pub model: Model,
    stage: Stage,
    size: State<Size>,
    full_height: State<f32>,
    compact_height: State<f32>,
    controls: State<bool>,
    blown: State<bool>,
    layers: State<crate::world::Layers>,
    glass: State<usize>,
    pointer: Pointer,
    last_frame: Rc<Cell<Option<Instant>>>,
    began: Rc<Cell<bool>>,
    move_window: State<bool>,
}

#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

impl Orbit {
    pub fn new() -> Self {
        let model = Model::new();
        Self {
            size: model.size.clone(),
            full_height: model.full_height.clone(),
            compact_height: model.compact_height.clone(),
            controls: model.controls.clone(),
            blown: model.blown.clone(),
            layers: model.layers.clone(),
            glass: model.glass.clone(),
            model,
            stage: Stage {
                canvas: SgfxCanvasHandle::new(),
                scene: Rc::new(RefCell::new(Space::new())),
                frame: State::new(
                    scarlet_ui::state::generate_state_id(),
                    Arc::new(SgfxCanvasFrame::new(0, Color::BLACK)),
                ),
            },
            pointer: Pointer::default(),
            last_frame: Rc::default(),
            began: Rc::default(),
            move_window: state(false),
        }
    }

    /// Everything the pointer does outside of the controls moves the camera.
    fn space_event(&self, event: &Event) -> bool {
        let model = &self.model;
        let pointer = &self.pointer;
        if pointer.claimed.take() && pointer.last.get().is_none() {
            model.world().hover(None);
            return false;
        }
        let begin = |x, y| {
            pointer.last.set(Some((x, y)));
            pointer.travel.set(0);
            model.world().grab();
        };
        let drag = |x: i32, y: i32| {
            if let Some((from_x, from_y)) = pointer.last.replace(Some((x, y))) {
                let (dx, dy) = (x - from_x, y - from_y);
                pointer.travel.set(pointer.travel.get() + dx.abs() + dy.abs());
                model.world().drag(dx as f32, dy as f32);
            }
        };
        let end = |x: i32, y: i32| {
            model.world().release();
            if pointer.last.take().is_some() && pointer.travel.get() < 6 {
                let found = model.world().body_at(Point::new(x as f32, y as f32));
                if let Some(body) = found {
                    model.run(Command::Visit(body));
                }
            }
        };
        match event {
            Event::Mouse(MouseEvent::ButtonPressed { button: MouseButton::Left, x, y, click_count }) => {
                if *click_count == 2 && model.world().body_at(Point::new(*x as f32, *y as f32)).is_none() {
                    model.run(Command::Overview);
                }
                if cfg!(target_os = "macos") && *y < (HEADER + HEADER_HEIGHT) as i32 {
                    self.move_window.set(true);
                    return true;
                }
                begin(*x, *y);
                true
            }
            Event::Mouse(MouseEvent::Moved { x, y }) => {
                if pointer.last.get().is_some() {
                    drag(*x, *y);
                    return true;
                }
                model.world().hover(Some(Point::new(*x as f32, *y as f32)));
                false
            }
            Event::Mouse(MouseEvent::Exited { .. }) => {
                model.world().hover(None);
                false
            }
            Event::Mouse(MouseEvent::ButtonReleased { button: MouseButton::Left, x, y, .. }) => {
                end(*x, *y);
                true
            }
            Event::Mouse(MouseEvent::ButtonCancelled { .. }) => {
                pointer.last.set(None);
                model.world().release();
                true
            }
            Event::Mouse(MouseEvent::Wheel { delta_y, .. }) => {
                model.world().zoom((*delta_y as f32 * -0.0032).clamp(-0.35, 0.35));
                true
            }
            Event::Touch(change) => {
                match change.phase {
                    TouchPhase::Down => begin(change.x, change.y),
                    TouchPhase::Move => drag(change.x, change.y),
                    TouchPhase::Up => end(change.x, change.y),
                    TouchPhase::Cancel => {
                        pointer.last.set(None);
                        model.world().release();
                    }
                }
                true
            }
            Event::TouchGesture(TouchGesture::Pinch { phase, scale, .. }) => {
                pointer.last.set(None);
                if *phase != GesturePhase::Started {
                    model.world().zoom((pointer.pinch.get().max(0.01) / scale.max(0.01)).ln());
                }
                pointer.pinch.set(*scale);
                true
            }
            _ => false,
        }
    }

    fn content(&self) -> impl View + Clone + 'static {
        let model = &self.model;
        let size = self.size.get();
        let (w, h) = (size.width, size.height);
        let shown = self.controls.get() && !self.blown.get();
        let blown = self.blown.get();
        let narrow = w < 760.0;
        let hot = &model.hot;

        // Where a control goes while it is hidden, or when the blast hits it.
        let part = |view: AnyView, x: f32, y: f32, away: (f32, f32)| {
            let far = if blown { 2.4 } else { 1.0 };
            let (dx, dy) = if shown { (0.0, 0.0) } else { (away.0 * far, away.1 * far) };
            any(floating(self.pointer.claim(ZStack::new(vec![view])), x + dx, y + dy)
                .opacity(if shown { 1.0 } else { 0.0 })
                .disabled(!shown))
        };

        let slot = ((w - 2.0 * MARGIN - 28.0) / BODIES.len() as f32).min(58.0);
        let dock_width = Dock::width(slot);
        let dock_y = h - MARGIN - DOCK_HEIGHT + if narrow { 4.0 } else { 0.0 };
        let wide = w >= 1080.0;
        // Beside the dock where there is room, above it otherwise.
        let beside = (w - dock_width) * 0.5 > INFO_WIDTH + MARGIN * 1.5;
        let info_width = if narrow { w - 2.0 * MARGIN } else { INFO_WIDTH };
        let bottom = if beside { h - MARGIN } else { dock_y - 12.0 };
        // How high the panel is depends on the font and on the story.
        let compact = narrow || self.full_height.get() > bottom - TOP;
        let info_y = if narrow { dock_y - self.compact_height.get() - 10.0 } else { TOP };

        let mut layers: Vec<AnyView> = vec![
            any(SgfxCanvas::from_state(self.stage.canvas, w, h, self.stage.frame.clone()).placeholder(Color::BLACK).frame(w, h)),
            any(HudView { hud: LiveHud(model.hud.clone()), size, paint: paint_overlay }),
        ];
        let words = Words {
            model: model.clone(),
            banner: model.banner.clone(),
            star: model.star.clone(),
            hot: hot.clone(),
            size: model.size.clone(),
        };
        // Words let the pointer through, but the button to undo everything does not.
        let words = if blown { any(self.pointer.claim(words)) } else { any(words) };
        layers.push(any(floating(ZStack::new(vec![words]), 0.0, (h - 260.0) * 0.5)));
        #[cfg(target_os = "macos")]
        let left = crate::title_bar::WIDTH + 4.0;
        #[cfg(not(target_os = "macos"))]
        let left = MARGIN + 2.0;
        let room = w - left - BAR_WIDTH - MARGIN * 2.0;
        if room > 34.0 {
            layers.push(part(any(TopBar::wordmark(room > 140.0)), left, HEADER + 6.0, (0.0, -90.0)));
        }
        let bar = TopBar { model: model.clone(), hot: hot.clone(), options: model.options.clone() };
        layers.push(part(any(bar), w - MARGIN - BAR_WIDTH, HEADER, (0.0, -90.0)));
        if self.layers.get().telemetry && !narrow {
            let view = HudView { hud: LiveHud(model.hud.clone()), size: Size::new(250.0, 76.0), paint: paint_telemetry };
            layers.push(any(glass(view.padding(12.0), 20.0).offset(w * 0.5 - 137.0, HEADER).key("telemetry")));
        }
        let panel = InfoPanel {
            model: model.clone(),
            selected: model.selected.clone(),
            rows: model.rows.clone(),
            hot: hot.clone(),
            width: info_width,
            compact,
            planned: wide,
        };
        layers.push(part(any(panel), MARGIN, info_y, (-info_width - 60.0, 0.0)));
        if wide {
            let time_y = h - MARGIN - TIME_HEIGHT;
            let plan = FlightPlan {
                model: model.clone(),
                route: model.route.clone(),
                voyage: model.voyage.clone(),
                dragged: model.dragged.clone(),
                targeted: model.targeted.clone(),
                hot: hot.clone(),
                height: (time_y - 12.0 - TOP).min(520.0),
            };
            let x = w - MARGIN - PLAN_WIDTH;
            layers.push(part(any(plan), x, TOP, (PLAN_WIDTH + 60.0, 0.0)));
            let time = TimeBar { model: model.clone(), paused: model.paused.clone(), hot: hot.clone() };
            layers.push(part(any(time), x, time_y, (PLAN_WIDTH + 60.0, 40.0)));
        }
        let dock = Dock {
            model: model.clone(),
            pointer: model.dock_pointer.clone(),
            selected: model.selected.clone(),
            slot,
            planned: wide,
        };
        layers.push(part(any(dock), (w - dock_width) * 0.5, dock_y, (0.0, DOCK_HEIGHT + 80.0)));
        layers.push(any(self.pointer.claim(Comparison {
            model: model.clone(),
            open: model.table.clone(),
            metric: model.metric.clone(),
            bars: model.bars.clone(),
            hot: hot.clone(),
            size: model.size.clone(),
        })));
        layers.push(any(self.pointer.claim(Palette {
            model: model.clone(),
            open: model.palette.clone(),
            query: model.query.clone(),
            cursor: model.cursor.clone(),
            size: model.size.clone(),
        })));

        let (events, resize) = (self.clone(), model.clone());
        let fresh = self.pointer.claimed.clone();
        let act = |command: Command| {
            let model = model.clone();
            move || model.run(command)
        };
        let step = |by: isize| {
            let model = model.clone();
            move || model.step(by)
        };
        let (back, explode) = (model.clone(), model.clone());
        ZStack::new(layers)
            .alignment(Alignment::TopLeading)
            .frame(f32::INFINITY, f32::INFINITY)
            .on_event(move |event| events.space_event(event))
            .on_event_capture(move |_| {
                fresh.set(false);
                false
            })
            .on_geometry_change(|geometry| geometry.size(), move |size| resize.resize(size))
            .on_shortcut(Shortcut::key(KeyCode::Space), act(Command::Pause))
            .on_shortcut(Shortcut::key(KeyCode::Right), step(1))
            .on_shortcut(Shortcut::key(KeyCode::Left), step(-1))
            .on_shortcut(Shortcut::CANCEL_ACTION, move || back.back())
            .on_shortcut(Shortcut::key(KeyCode::Char('g')), act(Command::GrandTour))
            .on_shortcut(Shortcut::key(KeyCode::Char('c')), act(Command::Compare))
            .on_shortcut(Shortcut::key(KeyCode::Char('h')), act(Command::Cinema))
            .on_shortcut(Shortcut::key(KeyCode::Char('t')), act(Command::Telemetry))
            .alert(
                model.asking.clone(),
                Alert::new("Blow up the Sun?")
                    .message("All planets will be affected.")
                    .button(AlertButton::cancel("Spare them"))
                    .button(AlertButton::destructive("Do it", move || explode.explode())),
            )
    }
}

impl Application for Orbit {
    fn scenes(&self) -> impl Scene {
        let window = Window::new("Orbit", self.clone())
            .scene_key("orbit")
            .size(WINDOW)
            .min_size(Size::new(420.0, 640.0))
            .palette(night())
            .tint(SCARLET)
            .background_color(Color::BLACK)
            .content_safe_area(scarlet_ui::SafeAreaEdges::NONE);
        #[cfg(target_os = "macos")]
        let window = window.window_title_bar(WindowTitleBar::SystemOverlay);
        window
    }

    fn on_window_created(&mut self, _: &WindowContext, _: &mut dyn PlatformWindow) {
        if !self.began.replace(true) {
            let model = self.model.clone();
            after(Duration::from_millis(500), move || model.open()).detach();
        }
        self.advance();
    }
    // Each frame follows the one before it, at the pace of the display.
    fn on_frame_presented(&mut self, _: &WindowContext) {
        self.advance();
    }
    fn on_render_error(&mut self, _: &WindowContext, failure: &scarlet_ui::RenderFailure) {
        match failure.kind {
            scarlet_ui::RenderFailureKind::Busy => return,
            scarlet_ui::RenderFailureKind::Rejected => self.advance(),
            _ => {}
        }
        eprintln!("[orbit] {failure}");
    }
    fn on_window_suspended_changed(&mut self, _: &WindowContext, suspended: bool) {
        self.last_frame.set(None);
        if !suspended {
            self.advance();
        }
    }
    fn on_window_sync(&mut self, _: &WindowContext, window: &mut dyn PlatformWindow) {
        #[cfg(target_os = "macos")]
        crate::title_bar::place_buttons(window, f64::from(HEADER + HEADER_HEIGHT * 0.5));
        if self.move_window.get() {
            self.move_window.set(false);
            let _ = window.request_move();
        }
    }
}

impl Orbit {
    /// Draw the next frame. This repaints two views and rebuilds none.
    pub fn draw(&self, delta: Duration) {
        let mut scene = self.stage.scene.borrow_mut();
        let shot = self.model.tick(delta, (scene.draws, scene.triangles));
        self.stage.frame.set(scene.frame(&shot));
    }

    fn advance(&self) {
        let now = Instant::now();
        let delta = self.last_frame.replace(Some(now)).map_or(Duration::ZERO, |last| now - last);
        self.draw(delta);
    }
}
