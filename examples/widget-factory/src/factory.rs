//! ScarletUI Widget Factory
//!
//! A standalone widget showcase application built with ScarletUI.
//! Displays all available widgets across multiple navigation pages
//! (Overview, Controls, Inputs, Display).

use scarlet_ui::hstack;
use scarlet_ui::prelude::*;
use scarlet_ui::vstack;
use scarlet_ui::{NavigationLink, NavigationView};
use scarlet_ui_macros::View;
use std::collections::BTreeSet;
use std::sync::{Arc, LazyLock};
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

mod samples;
use samples::Samples;

// Real scene content behind the stock controls. Changing the save counter
// changes this scene so stale/flattened backdrop caches are visible immediately.
#[derive(Clone)]
struct MaterialBackdrop {
    phase: usize,
}

struct MaterialBackdropRender {
    phase: usize,
    size: Size,
}

impl View for MaterialBackdrop {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(scarlet_ui::RenderElement::new(
            self.clone(),
            MaterialBackdropRender {
                phase: self.phase,
                size: Size::ZERO,
            },
        ))
    }
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

impl scarlet_ui::ElementRenderObject for MaterialBackdropRender {
    fn layout(&mut self, constraints: scarlet_ui::LayoutConstraints) -> Size {
        self.size = constraints.constrain(Size::new(760.0, 140.0));
        self.size
    }
    fn size(&self) -> Size {
        self.size
    }
    fn render(&mut self) {}
    fn hit_test(&self, _: Point) -> bool {
        false
    }
    fn paint_outsets(&self) -> scarlet_ui::EdgeInsets {
        scarlet_ui::EdgeInsets::all(12.0)
    }
    fn paint(&self, ctx: &mut scarlet_ui::renderer::PaintContext<'_>, origin: Point) -> bool {
        let panel = Rect::from_xywh(
            origin.x - 12.0,
            origin.y,
            self.size.width + 24.0,
            self.size.height,
        );
        ctx.push_rounded_clip(panel, 20.0);
        // The text on it is dark in the light scheme and light in the dark one.
        let (ground, colors, line_color) = match ColorPalette::current().scheme() {
            ColorScheme::Light => (
                Color::rgb(218, 225, 237),
                [
                    Color::rgb(168, 198, 207),
                    Color::rgb(213, 183, 181),
                    Color::rgb(186, 185, 214),
                ],
                Color::WHITE.with_opacity(0.30),
            ),
            ColorScheme::Dark => (
                Color::rgb(36, 41, 52),
                [
                    Color::rgb(38, 72, 84),
                    Color::rgb(92, 56, 54),
                    Color::rgb(62, 58, 98),
                ],
                Color::WHITE.with_opacity(0.12),
            ),
        };
        ctx.fill_rect(panel, ground);
        let cell = panel.size.width / 3.0;
        for index in 0..3 {
            let x = panel.origin.x + cell * index as f32;
            let rect = Rect::from_xywh(x, panel.origin.y, cell, panel.size.height);
            ctx.fill_rect(rect, colors[(index + self.phase) % colors.len()]);
            // Small actual scene detail makes the material's spatial blur
            // distinguishable from an ordinary translucent colored rectangle.
            for line in 0..7 {
                let y = panel.origin.y + 14.0 + line as f32 * 19.0;
                ctx.fill_rect(Rect::from_xywh(x + 10.0, y, cell - 20.0, 1.0), line_color);
            }
        }
        ctx.pop_clip();
        true
    }
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn update(&mut self, view: &dyn View) -> scarlet_ui::element::UpdateResult {
        let Some(view) = view.as_any().downcast_ref::<MaterialBackdrop>() else {
            return scarlet_ui::element::UpdateResult::Replaced;
        };
        if self.phase == view.phase {
            return scarlet_ui::element::UpdateResult::NoChange;
        }
        self.phase = view.phase;
        scarlet_ui::element::UpdateResult::Updated
    }
}

fn split_layout_for_selection(selection: usize) -> (SplitAxis, SplitAxisPolicy) {
    match selection {
        1 => (SplitAxis::Vertical, SplitAxisPolicy::Fixed),
        2 => (SplitAxis::Horizontal, SplitAxisPolicy::AdaptiveStack),
        _ => (SplitAxis::Horizontal, SplitAxisPolicy::Fixed),
    }
}

fn split_minimum_extents_for_selection(selection: usize) -> (f32, f32) {
    match selection {
        1 | 2 => (40.0, 40.0),
        _ => (72.0, 120.0),
    }
}

fn tab_bar_placement_for_selection(selection: usize) -> TabBarPlacement {
    match selection {
        1 => TabBarPlacement::Bottom,
        2 => TabBarPlacement::Automatic,
        _ => TabBarPlacement::Top,
    }
}

// Decorations use current UTF-8 byte offsets, not stale positions from the
// initial document. Editing or deleting a heading/TODO updates its paint only.
fn text_decorations(text: &str) -> (Vec<TextStyleSpan>, Vec<TextDiagnosticSpan>) {
    let heading = AdaptiveColor::new(Color::rgb(52, 100, 180), Color::rgb(126, 176, 255)).current();
    let todo = AdaptiveColor::new(Color::rgb(200, 75, 40), Color::rgb(255, 138, 101)).current();
    let mut headings = Vec::new();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let content = line.trim_end_matches(['\r', '\n']);
        if content.starts_with("# ") {
            headings.push(TextStyleSpan {
                range: offset..offset + content.len(),
                color: heading,
            });
        }
        offset += line.len();
    }
    let diagnostics = text
        .match_indices("TODO")
        .map(|(start, word)| TextDiagnosticSpan {
            range: start..start + word.len(),
            color: todo,
        })
        .collect();
    (headings, diagnostics)
}

/// A small drawing app using the shared GPU canvas and ordinary UI controls.
#[cfg(any(target_arch = "wasm32", test))]
#[derive(Clone, Debug, PartialEq)]
struct SketchStroke {
    points: Vec<Point>, // normalized paper coordinates, preserved through resize
    color: [f32; 4],
    width: f32,
}

#[cfg(any(target_arch = "wasm32", test))]
#[derive(Clone)]
pub(crate) struct Specimen {
    strokes: State<Vec<SketchStroke>>,
    color: State<usize>,
    line_width: State<f32>,
    width: State<f32>,
    active: std::rc::Rc<std::cell::Cell<bool>>,
    touch_id: std::rc::Rc<std::cell::Cell<Option<u64>>>,
    revision: std::rc::Rc<std::cell::Cell<u64>>,
    canvas: SgfxCanvasHandle,
    mesh: scarlet_ui::SgfxMeshHandle,
    frame: State<Arc<SgfxCanvasFrame>>,
}

#[cfg(any(target_arch = "wasm32", test))]
impl Specimen {
    const PAPER_HEIGHT: f32 = 184.0;
    const COLORS: [[f32; 4]; 4] = [
        [0.20, 0.24, 0.29, 1.0],
        [0.72, 0.24, 0.25, 1.0],
        [0.22, 0.43, 0.66, 1.0],
        [0.25, 0.51, 0.40, 1.0],
    ];

    pub(crate) fn new() -> Self {
        let ink = Self::COLORS[0];
        let ridge = SketchStroke {
            points: vec![
                Point::new(0.12, 0.76),
                Point::new(0.34, 0.29),
                Point::new(0.50, 0.57),
                Point::new(0.64, 0.38),
                Point::new(0.88, 0.76),
            ],
            color: ink,
            width: 2.5,
        };
        let horizon = SketchStroke {
            points: vec![Point::new(0.12, 0.80), Point::new(0.88, 0.80)],
            color: ink,
            width: 2.0,
        };
        let sun = SketchStroke {
            points: (0..=40)
                .map(|i| {
                    let t = i as f32 * std::f32::consts::TAU / 40.0;
                    Point::new(0.73 + t.cos() * 0.055, 0.27 + t.sin() * 0.11)
                })
                .collect(),
            color: Self::COLORS[1],
            width: 2.5,
        };
        let app = Self {
            strokes: State::new(StateId::new(120), vec![ridge, horizon, sun]),
            color: State::new(StateId::new(121), 0),
            line_width: State::new(StateId::new(122), 3.0),
            width: State::new(StateId::new(123), 400.0),
            active: Default::default(),
            touch_id: Default::default(),
            revision: Default::default(),
            canvas: SgfxCanvasHandle::new(),
            mesh: scarlet_ui::SgfxMeshHandle::new(),
            frame: State::new(
                StateId::new(124),
                Arc::new(SgfxCanvasFrame::new(0, Color::WHITE)),
            ),
        };
        app.refresh_frame();
        app
    }

    fn paper_width(&self) -> f32 {
        self.width.get() - 24.0
    }
    fn resize_specimen(&self, width: f32) {
        let width = width.max(300.0);
        if self.width.get() != width {
            self.active.set(false);
            self.touch_id.set(None);
            self.width.set(width);
            self.refresh_frame();
        }
    }
    fn point(&self, x: f32, y: f32) -> Point {
        Point::new(
            (x / self.paper_width()).clamp(0.0, 1.0),
            (y / Self::PAPER_HEIGHT).clamp(0.0, 1.0),
        )
    }
    fn begin_stroke(&self, x: f32, y: f32) {
        let mut strokes = self.strokes.get();
        if strokes.len() >= 128 || strokes.iter().map(|s| s.points.len()).sum::<usize>() >= 4096 {
            return;
        }
        strokes.push(SketchStroke {
            points: vec![self.point(x, y)],
            color: Self::COLORS[self.color.get()],
            width: self.line_width.get(),
        });
        self.active.set(true);
        self.strokes.set(strokes);
        self.refresh_frame();
    }
    fn extend_stroke(&self, x: f32, y: f32) {
        if !self.active.get() {
            return;
        }
        let point = self.point(x, y);
        let mut strokes = self.strokes.get();
        // Keep total mesh/upload memory bounded even during a long drawing session.
        if strokes.iter().map(|s| s.points.len()).sum::<usize>() >= 4096 {
            return;
        }
        let Some(stroke) = strokes.last_mut() else {
            return;
        };
        if stroke.points.len() >= 2048 {
            return;
        }
        if let Some(last) = stroke.points.last() {
            let dx = (point.x - last.x) * self.paper_width();
            let dy = (point.y - last.y) * Self::PAPER_HEIGHT;
            if dx * dx + dy * dy < 1.0 {
                return;
            }
        }
        stroke.points.push(point);
        self.strokes.set(strokes);
        self.refresh_frame();
    }
    fn clear(&self) {
        self.active.set(false);
        self.touch_id.set(None);
        self.strokes.set(Vec::new());
        self.refresh_frame();
    }
    fn undo(&self) {
        self.active.set(false);
        self.touch_id.set(None);
        let mut strokes = self.strokes.get();
        if strokes.pop().is_some() {
            self.strokes.set(strokes);
            self.refresh_frame();
        }
    }
    fn paper_event(&self, event: &Event) -> bool {
        use scarlet_ui::event::{GesturePhase, TouchGesture, TouchPhase};
        match event {
            Event::Touch(change) => {
                match change.phase {
                    TouchPhase::Down if self.touch_id.get().is_none() => {
                        self.active.set(false);
                        self.begin_stroke(change.x, change.y);
                        if self.active.get() {
                            self.touch_id.set(Some(change.id));
                        }
                    }
                    TouchPhase::Down => self.active.set(false),
                    TouchPhase::Move if self.touch_id.get() == Some(change.id) => {
                        self.extend_stroke(change.x, change.y);
                    }
                    TouchPhase::Up | TouchPhase::Cancel
                        if self.touch_id.get() == Some(change.id) =>
                    {
                        if change.phase == TouchPhase::Up {
                            self.extend_stroke(change.x, change.y);
                        }
                        self.active.set(false);
                        self.touch_id.set(None);
                    }
                    _ => return false,
                }
                true
            }
            // The arena cancels a pending press both when a drag wins and when
            // another contact intervenes. Only an awarded drag may resume it.
            Event::TouchGesture(TouchGesture::CancelPress { id })
                if self.touch_id.get() == Some(*id) =>
            {
                self.active.set(false);
                true
            }
            Event::TouchGesture(TouchGesture::Drag { id, phase, .. })
                if self.touch_id.get() == Some(*id) =>
            {
                match phase {
                    GesturePhase::Started => self.active.set(true),
                    GesturePhase::Cancelled | GesturePhase::Ended => self.active.set(false),
                    GesturePhase::Moved => {}
                }
                true
            }
            Event::TouchGesture(TouchGesture::Pinch { .. }) => self.active.replace(false),

            Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x,
                y,
                ..
            }) => {
                self.begin_stroke(*x, *y);
                true
            }
            Event::Mouse(MouseEvent::Moved { x, y }) if self.active.get() => {
                self.extend_stroke(*x, *y);
                true
            }
            Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x,
                y,
                ..
            }) => {
                let active = self.active.get();
                self.extend_stroke(*x, *y);
                self.active.set(false);
                active
            }
            Event::Mouse(MouseEvent::ButtonCancelled { .. })
            | Event::Focus(scarlet_ui::event::FocusEvent::Lost) => {
                self.touch_id.set(None);
                self.active.replace(false)
            }
            _ => false,
        }
    }

    fn refresh_frame(&self) {
        let width = self.paper_width();
        let height = Self::PAPER_HEIGHT;
        let mut vertices = Vec::new();
        let mut triangle = |a: Point, b: Point, c: Point, color: [f32; 4]| {
            for p in [a, b, c] {
                vertices.push(SgfxCanvasVertex::new(
                    [2.0 * p.x / width - 1.0, 1.0 - 2.0 * p.y / height, 0.0, 1.0],
                    color,
                ));
            }
        };
        for stroke in self.strokes.get() {
            let points: Vec<Point> = stroke
                .points
                .iter()
                .map(|p| Point::new(p.x * width, p.y * height))
                .collect();
            let radius = stroke.width * 0.5;
            for pair in points.windows(2) {
                let a = pair[0];
                let b = pair[1];
                let dx = b.x - a.x;
                let dy = b.y - a.y;
                let length = (dx * dx + dy * dy).sqrt();
                if length < 0.001 {
                    continue;
                }
                let nx = -dy / length * radius;
                let ny = dx / length * radius;
                let corners = [
                    Point::new(a.x + nx, a.y + ny),
                    Point::new(a.x - nx, a.y - ny),
                    Point::new(b.x - nx, b.y - ny),
                    Point::new(b.x + nx, b.y + ny),
                ];
                triangle(corners[0], corners[1], corners[2], stroke.color);
                triangle(corners[0], corners[2], corners[3], stroke.color);
            }
            // Round joins and end caps, including a visible dot for a tap.
            for p in points {
                for i in 0..12 {
                    let a = i as f32 * std::f32::consts::TAU / 12.0;
                    let b = (i + 1) as f32 * std::f32::consts::TAU / 12.0;
                    triangle(
                        p,
                        Point::new(p.x + a.cos() * radius, p.y + a.sin() * radius),
                        Point::new(p.x + b.cos() * radius, p.y + b.sin() * radius),
                        stroke.color,
                    );
                }
            }
        }
        let revision = self.revision.get().wrapping_add(1);
        self.revision.set(revision);
        let mut frame = SgfxCanvasFrame::new(revision, Color::rgb(252u8, 251u8, 248u8))
            .reference_aspect(width / height);
        if !vertices.is_empty() {
            frame = frame.draw(SgfxCanvasDraw::new(
                SgfxMesh::with_handle(self.mesh, revision, vertices),
                [
                    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
                ],
            ));
        }
        self.frame.set(Arc::new(frame));
    }

    fn swatch(&self, index: usize) -> impl View + Clone + use<> {
        let selected = self.color.clone();
        let rgba = Self::COLORS[index];
        let color = Color::rgba_f32(rgba[0], rgba[1], rgba[2], rgba[3]);
        let button = Button::new("")
            .background_color(color)
            .on_click(move || selected.set(index));
        let button = if self.color.get() == index {
            button.icon(Icon::Check).icon_color(Color::WHITE)
        } else {
            button
        };
        button.frame(26.0, 26.0)
    }
    fn body(&self) -> impl View + Clone + use<> {
        let undo = self.clone();
        let clear = self.clone();
        let paper = self.clone();
        vstack![
            hstack![
                Text::new("Sketch").font_size(18.0),
                Spacer::new(),
                Button::new("Undo").on_click(move || undo.undo()),
                Button::new("Clear").on_click(move || clear.clear())
            ]
            .spacing(8.0),
            SgfxCanvas::from_state(
                self.canvas,
                self.paper_width(),
                Self::PAPER_HEIGHT,
                self.frame.clone()
            )
            .on_event(move |e| paper.paper_event(e))
            .border(Color::rgb(224u8, 223u8, 219u8), 1.0),
            hstack![
                self.swatch(0),
                self.swatch(1),
                self.swatch(2),
                self.swatch(3),
                Spacer::new(),
                Slider::new(self.line_width.clone())
                    .min(1.0)
                    .max(8.0)
                    .accessibility_label("Line width")
                    .frame((self.paper_width() - 144.0).max(100.0), 26.0)
            ]
            .spacing(6.0),
        ]
        .spacing(10.0)
        .padding(12.0)
    }
}

#[cfg(any(target_arch = "wasm32", test))]
impl View for Specimen {
    fn create_element(&self) -> Box<dyn Element> {
        self.body().create_element()
    }
    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.color, &self.line_width, &self.width]
    }
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}
#[cfg(any(target_arch = "wasm32", test))]
impl Application for Specimen {
    fn on_window_created(
        &mut self,
        _: &scarlet_ui::WindowContext,
        window: &mut dyn scarlet_ui::platform::PlatformWindow,
    ) {
        self.resize_specimen(window.size().width);
    }
    fn on_window_resize(&mut self, _: &scarlet_ui::WindowContext, width: u32, _: u32) {
        self.resize_specimen(width as f32);
    }
    fn scenes(&self) -> impl Scene {
        WindowGroup::new(
            "specimen",
            Window::new("Sketch", self.body()).size(Size::new(self.width.get(), 300.0)),
        )
    }
}

// ScrollView supplies a finite viewport to its child. Factory pages instead
// measure their rows at that width and their natural height, so stacked examples
// remain reachable without hand-maintained content-height constants.
#[derive(Clone, PartialEq)]
struct FactoryPageLayout;

impl Layout for FactoryPageLayout {
    type Cache = ();

    fn size(
        &self,
        proposal: LayoutConstraints,
        children: &mut LayoutChildren<'_>,
        _: &mut (),
    ) -> Size {
        let width = proposal.max_width;
        let natural = LayoutConstraints::new(width, width, 0.0, f32::INFINITY);
        let page = children.get(0).map(|mut page| page.measure(natural));
        page.unwrap_or(Size::ZERO)
    }

    fn place(&self, _: Rect, children: &mut LayoutChildren<'_>, _: &mut ()) {
        if let Some(mut page) = children.get(0) {
            page.place(Point::ZERO);
        }
    }

    fn is_same_as(&self, other: &Self) -> bool {
        self == other
    }
}

#[derive(Clone)]
struct Planet {
    name: &'static str,
    kind: &'static str,
    radius_km: u32,
    moons: u32,
}

const fn planet(name: &'static str, kind: &'static str, radius_km: u32, moons: u32) -> Planet {
    Planet {
        name,
        kind,
        radius_km,
        moons,
    }
}

const PLANETS: [Planet; 8] = [
    planet("Mercury", "Rocky", 2_440, 0),
    planet("Venus", "Rocky", 6_052, 0),
    planet("Earth", "Rocky", 6_371, 1),
    planet("Mars", "Rocky", 3_390, 2),
    planet("Jupiter", "Gas giant", 69_911, 95),
    planet("Saturn", "Gas giant", 58_232, 146),
    planet("Uranus", "Ice giant", 25_362, 28),
    planet("Neptune", "Ice giant", 24_622, 16),
];

const SONGS: [&str; 5] = ["Overture", "Nocturne", "Waltz", "Scherzo", "Finale"];

/// What is in a place of the tree.
fn places_in(place: &str) -> Vec<&'static str> {
    match place {
        "Earth" => vec!["Asia", "Europe"],
        "Asia" => vec!["Kyoto", "Tashkent"],
        "Europe" => vec!["Lisbon", "Prague"],
        "Moon" => vec!["Sea of Rains", "Tycho"],
        _ => Vec::new(),
    }
}

/// How strongly the rows of a group of settings are written.
struct RowTone;

impl EnvironmentKey for RowTone {
    type Value = TextTone;

    fn default_value() -> TextTone {
        TextTone::Primary
    }
}

static LANDSCAPE: LazyLock<Image> =
    LazyLock::new(|| Image::from_bytes(include_bytes!("../assets/landscape.svg")));
static BOAT: LazyLock<Image> =
    LazyLock::new(|| Image::from_bytes(include_bytes!("../assets/boat.svg")));
static BALL: LazyLock<Image> =
    LazyLock::new(|| Image::from_bytes(include_bytes!("../assets/ball.png")));

/// A card on the board, and the column it is in.
#[derive(Clone)]
struct Card {
    title: &'static str,
    column: usize,
}

const COLUMNS: [&str; 3] = ["To do", "Doing", "Done"];
const CARDS: [Card; 5] = [
    card("Sketch the icon", 0),
    card("Write the guide", 0),
    card("Test on a tablet", 0),
    card("Fix the tooltip", 1),
    card("Pick a name", 2),
];

const fn card(title: &'static str, column: usize) -> Card {
    Card { title, column }
}

/// What is dragged from card to card and from column to column.
#[derive(Clone)]
struct DraggedCard(&'static str);

/// Cards that make room while one of them is dragged over the others.
#[derive(View, Clone)]
#[view(body = content)]
struct Board {
    cards: State<Vec<Card>>,
    dragged: State<Option<&'static str>>,
    #[view(untracked)]
    width: f32,
}

impl Board {
    /// Move a card in front of another one, or to the end of a column.
    fn place(cards: &State<Vec<Card>>, title: &str, column: usize, before: Option<&str>) {
        with_animation(Animation::ease_out(Duration::from_millis(160)), || {
            cards.update(|cards| {
                let Some(from) = cards.iter().position(|card| card.title == title) else {
                    return;
                };
                let to =
                    before.and_then(|before| cards.iter().position(|card| card.title == before));
                let mut card = cards.remove(from);
                card.column = column;
                cards.insert(to.unwrap_or(cards.len()).min(cards.len()), card);
            });
        });
    }

    fn card(&self, card: &Card, width: f32) -> impl View + Clone + use<> {
        let (title, column) = (card.title, card.column);
        let (cards, dragged) = (self.cards.clone(), self.dragged.clone());
        let opacity = if self.dragged.get() == Some(title) {
            0.35
        } else {
            1.0
        };
        Surface::new(
            Text::new(title)
                .text_style(TextStyle::Callout)
                .padding(8.0)
                .frame_width(width)
                .content_alignment(Alignment::Leading),
            SurfaceRole::Canvas,
        )
        .corner_radius(8.0)
        .border_rounded(SystemColor::Border, 1.0, 8.0)
        .opacity(opacity)
        .draggable(DraggedCard(title))
        .on_drag(move |active| dragged.set(active.then_some(title)))
        .drop_destination(|_: DraggedCard, _| {})
        .on_enter(move |card| {
            if card.0 != title {
                Self::place(&cards, card.0, column, Some(title));
            }
        })
        .key(title)
    }

    fn content(&self) -> impl View + Clone + use<> {
        let width = (self.width - 16.0) / 3.0;
        let columns = (0..COLUMNS.len())
            .map(|column| {
                let cards = self.cards.clone();
                let mut views: Vec<Box<dyn View>> = vec![Box::new(
                    Text::new(COLUMNS[column])
                        .text_style(TextStyle::Caption)
                        .tone(TextTone::Secondary),
                )];
                views.extend(
                    self.cards
                        .get()
                        .iter()
                        .filter(|card| card.column == column)
                        .map(|card| Box::new(self.card(card, width - 16.0)) as Box<dyn View>),
                );
                Box::new(
                    Surface::new(
                        VStack::new(views)
                            .spacing(6.0)
                            .alignment(Alignment::TopLeading)
                            .padding(8.0)
                            .frame(width, 210.0)
                            .content_alignment(Alignment::TopLeading),
                        SurfaceRole::Section,
                    )
                    .corner_radius(10.0)
                    .drop_destination(|_: DraggedCard, _| {})
                    .on_enter(move |card| {
                        let there = cards
                            .get()
                            .iter()
                            .any(|other| other.title == card.0 && other.column == column);
                        if !there {
                            Self::place(&cards, card.0, column, None);
                        }
                    }),
                ) as Box<dyn View>
            })
            .collect::<Vec<_>>();
        HStack::new(columns)
            .spacing(8.0)
            .alignment(Alignment::TopLeading)
    }
}

/// What was dropped, and whether more is above the place for it.
#[derive(Clone, Default)]
struct Dropped {
    targeted: bool,
    files: Vec<String>,
}

/// Takes files from the file manager, also in a browser.
#[derive(View, Clone)]
#[view(body = content)]
struct DropArea {
    dropped: State<Dropped>,
    #[view(untracked)]
    width: f32,
}

impl DropArea {
    const MOST_BYTES: u64 = 64 << 20;

    fn read(dropped: &State<Dropped>, files: &DroppedFiles) {
        dropped
            .update(|dropped| dropped.files = vec![String::from("Reading"); files.files().len()]);
        for (index, file) in files.files().iter().enumerate() {
            let name = file.name().unwrap_or_default().to_owned();
            let dropped = dropped.clone();
            file.read_up_to(Self::MOST_BYTES, move |contents| {
                let line = match contents {
                    Ok(contents) => format!("{name}, {} bytes", contents.len()),
                    Err(error) => format!("{name}: {error}"),
                };
                dropped.update(|dropped| {
                    // Others may have been dropped since.
                    if let Some(place) = dropped.files.get_mut(index) {
                        *place = line;
                    }
                });
            });
        }
    }

    fn content(&self) -> impl View + Clone + use<> {
        let Dropped { targeted, files } = self.dropped.get();
        let text = if files.is_empty() {
            String::from("Drop files here")
        } else {
            files.join("\n")
        };
        let (dropped, highlighted) = (self.dropped.clone(), self.dropped.clone());
        let border = if targeted {
            SystemColor::Primary
        } else {
            SystemColor::Border
        };
        Surface::new(
            Text::new(text)
                .text_style(TextStyle::Callout)
                .tone(TextTone::Secondary)
                .padding(12.0)
                .frame_width(self.width),
            SurfaceRole::Section,
        )
        .corner_radius(10.0)
        .border_rounded(border, if targeted { 2.0 } else { 1.0 }, 10.0)
        .drop_destination(move |files: DroppedFiles, _| Self::read(&dropped, &files))
        .on_targeted(move |on| highlighted.update(|dropped| dropped.targeted = on))
    }
}

/// A square that is dragged about. Holding it changes its color, and clicking
/// it twice puts it back.
#[derive(View, Clone)]
#[view(body = content)]
struct MovableSquare {
    at: State<Offset>,
    before: State<Offset>,
    marked: State<bool>,
    #[view(untracked)]
    width: f32,
}

impl MovableSquare {
    const SIDE: f32 = 64.0;
    const HEIGHT: f32 = 140.0;

    /// Changes the square with a short movement instead of a jump.
    fn settle(change: impl FnOnce()) {
        with_animation(Animation::spring(Duration::from_millis(350), 0.8), change);
    }

    fn content(&self) -> impl View + Clone + use<> {
        let (at, before) = (self.at.clone(), self.before.clone());
        let (home, marked) = (self.at.clone(), self.marked.clone());
        let most = Offset::new(self.width - Self::SIDE, Self::HEIGHT - Self::SIDE);
        let color = if marked.get() {
            SystemColor::Success
        } else {
            SystemColor::Primary
        };
        let area = Surface::new(
            Rectangle::new()
                .fill(color)
                .corner_radius(12.0)
                .frame(Self::SIDE, Self::SIDE)
                .on_drag_gesture(DragGesture::new(), move |drag| match drag.phase {
                    GesturePhase::Started => before.set(at.get()),
                    GesturePhase::Cancelled => Self::settle(|| at.set(before.get())),
                    _ => {
                        let (from, by) = (before.get(), drag.translation);
                        at.set(Offset::new(
                            (from.dx + by.dx).clamp(0.0, most.dx),
                            (from.dy + by.dy).clamp(0.0, most.dy),
                        ));
                    }
                })
                .on_tap_gesture(2, move |_| {
                    Self::settle(|| home.set(Offset::new(0.0, 0.0)));
                })
                .on_long_press_gesture(LongPressGesture::new(), move |_| {
                    Self::settle(|| marked.update(|marked| *marked = !*marked));
                })
                .offset(self.at.get().dx, self.at.get().dy)
                .frame(self.width, Self::HEIGHT)
                .content_alignment(Alignment::TopLeading),
            SurfaceRole::Section,
        )
        .corner_radius(12.0);
        vstack![
            area,
            Text::new("Drag it. Double-click to send it back. Hold it to change its color.")
                .text_style(TextStyle::Caption)
                .tone(TextTone::Secondary)
                .line_limit(None)
                .frame_width(self.width)
                .content_alignment(Alignment::Leading),
        ]
        .spacing(6.0)
        .alignment(Alignment::Leading)
    }
}

/// A strip that shows below the pointer where a click with Alt would cut it.
#[derive(View, Clone)]
#[view(body = content)]
struct CutStrip {
    cut: State<Option<f32>>,
    #[view(untracked)]
    width: f32,
}

impl CutStrip {
    const HEIGHT: f32 = 58.0;

    fn content(&self) -> impl View + Clone + use<> {
        let cut = self.cut.clone();
        let hint = Text::new("Hold Alt or Option here")
            .text_style(TextStyle::Callout)
            .tone(TextTone::Secondary)
            .frame(self.width, Self::HEIGHT);
        let line = self.cut.get().map(|at| {
            Rectangle::new()
                .fill(SystemColor::Error)
                .frame(1.0, Self::HEIGHT)
                .offset(at, 0.0)
        });
        ZStack::new((hint, line))
            .alignment(Alignment::TopLeading)
            .background(SystemColor::SurfaceVariant)
            .clip_radius(10.0)
            .on_pointer_hover(move |hover| {
                let at = match hover {
                    HoverPhase::Active(hover) if hover.modifiers.alt => Some(hover.position.x),
                    _ => None,
                };
                if cut.get() != at {
                    cut.set(at);
                }
            })
    }
}

/// The colors of the controls with a style of their own: one to put white on,
/// and one for text and lines. A disabled one fades its colors: the page stays
/// one kept picture, which `.opacity` would split.
fn violet() -> (Color, Color) {
    let fill = AdaptiveColor::new(Color::rgb(98, 84, 222), Color::rgb(112, 98, 238));
    let ink = AdaptiveColor::new(Color::rgb(98, 84, 222), Color::rgb(178, 169, 255));
    (fill.current(), ink.current())
}

/// Flat buttons that grow a little under the pointer and sink when pressed.
#[derive(Clone, Copy, PartialEq)]
enum FlatButton {
    /// For what most people want to do.
    Filled,
    Tinted,
}

impl ButtonStyle for FlatButton {
    fn body(&self, button: ButtonStyleConfig) -> Box<dyn View> {
        let (violet, light) = violet();
        let shown = if button.enabled { 1.0 } else { 0.45 };
        let level = match (button.pressed, button.hovered) {
            (true, _) => 2.0,
            (_, true) => 1.0,
            _ => 0.0,
        };
        let (fill, ink) = match self {
            Self::Filled => (
                violet
                    .interpolate(&Color::BLACK, 0.09 * level)
                    .with_opacity(shown),
                Color::WHITE.with_opacity(shown),
            ),
            Self::Tinted => (
                light.with_opacity((0.13 + 0.08 * level) * shown),
                light.with_opacity(shown),
            ),
        };
        let scale = [1.0, 1.03, 0.95][level as usize];
        let ring = if button.focus_ring {
            light
        } else {
            Color::TRANSPARENT
        };
        Box::new(
            button
                .label
                .color(ink)
                .padding_insets(EdgeInsets::new(16.0, 8.0, 16.0, 8.0))
                .background(fill)
                .clip_radius(12.0)
                .padding(4.0)
                .border_rounded(ring, 2.0, 16.0)
                .scale_effect(scale)
                .animation(Animation::spring(Duration::from_millis(260), 0.65), level),
        )
    }
}

/// A switch whose thumb has a check mark while it is on, and gets longer while
/// it is held.
#[derive(Clone, Copy, PartialEq)]
struct CheckSwitch;

impl ToggleStyle for CheckSwitch {
    fn body(&self, toggle: ToggleStyleConfig) -> Box<dyn View> {
        const THUMB: f32 = 20.0;
        const WAY: f32 = 20.0;
        let (violet, light) = violet();
        let shown = if toggle.enabled { 1.0 } else { 0.45 };
        let shade = if toggle.hovered { 0.08 } else { 0.0 };
        let track = if toggle.is_on {
            violet.interpolate(&Color::BLACK, shade).with_opacity(shown)
        } else {
            let gray = ColorPalette::current().text_primary();
            gray.with_opacity((0.2 + shade) * shown)
        };
        let ring = if toggle.focus_ring {
            light
        } else {
            Color::TRANSPARENT
        };
        // It gets longer towards the middle.
        let longer = if toggle.pressed { 5.0 } else { 0.0 };
        let before = if toggle.is_on { WAY - longer } else { 0.0 };
        let mark = IconView::new(Icon::Check)
            .weight(IconWeight::Bold)
            .color(violet.with_opacity(shown))
            .padding(3.0)
            .scale_effect(if toggle.is_on { 1.0 } else { 0.0 });
        let thumb = mark
            .frame(THUMB + longer, THUMB)
            .background(Color::WHITE.with_opacity(shown))
            .clip_radius(THUMB / 2.0)
            .offset(before, 0.0);
        Box::new(
            hstack![thumb, Spacer::new()]
                .spacing(0.0)
                .frame(THUMB + WAY, THUMB)
                .padding(4.0)
                .background(track)
                .clip_radius(THUMB / 2.0 + 4.0)
                .padding(4.0)
                .border_rounded(ring, 2.0, THUMB / 2.0 + 8.0)
                .animation(
                    Animation::spring(Duration::from_millis(320), 0.75),
                    (toggle.is_on, toggle.pressed, toggle.hovered),
                ),
        )
    }
}

/// A control of which only the look is written here. A double click brings it
/// back to 0 dB.
#[derive(View, Clone)]
#[view(body = content)]
struct LevelKnob {
    level: State<f32>,
    #[view(untracked)]
    enabled: bool,
}

impl LevelKnob {
    fn content(&self) -> impl View + Clone + use<> {
        let spoken = |level: f32| format!("{level:.0} dB");
        let knob = ValueControl::new(self.level.clone(), -60.0..=6.0)
            .snap(1.0)
            .reset_to(0.0)
            .value_text(spoken)
            .enabled(self.enabled)
            .content(KnobFace::view)
            .accessibility_label("Level");
        let tone = if self.enabled {
            TextTone::Secondary
        } else {
            TextTone::Tertiary
        };
        hstack![
            knob,
            Text::new(spoken(self.level.get()))
                .text_style(TextStyle::Callout)
                .tone(tone)
                .frame_width(48.0),
        ]
        .spacing(10.0)
    }
}

#[derive(Clone, Copy, PartialEq)]
struct KnobFace {
    fraction: f32,
    dragging: bool,
    hovered: bool,
    focus_ring: bool,
    enabled: bool,
}

impl KnobFace {
    const DIAMETER: f32 = 40.0;
    const RING: f32 = 4.0;
    /// Three quarters of a circle, open at the bottom.
    const START: f32 = 135.0;
    const SWEEP: f32 = 270.0;

    fn view(state: ValueControlState<f32>) -> impl View + Clone + use<> {
        let face = Self {
            fraction: state.fraction as f32,
            dragging: state.dragging,
            hovered: state.hovered,
            focus_ring: state.focus_ring,
            enabled: state.enabled,
        };
        Drawing::of(face, |ctx, size, face| face.draw(ctx, size))
            .paint_outsets(EdgeInsets::all(4.0))
            .frame(Self::DIAMETER, Self::DIAMETER)
    }

    fn draw(&self, ctx: &mut PaintContext<'_>, size: Size) {
        let palette = ColorPalette::current();
        let center = Point::new(size.width / 2.0, size.height / 2.0);
        let outside = size.width.min(size.height) / 2.0;
        let (start, sweep) = (Self::START.to_radians(), Self::SWEEP.to_radians());
        let accent = match (self.enabled, self.dragging) {
            (false, _) => palette.primary().with_opacity(0.4),
            (_, true) => palette.primary().darken(0.035),
            _ => palette.primary(),
        };
        let ring = outside - Self::RING / 2.0;
        let track = palette.text_primary().with_opacity(0.13);
        ctx.stroke_arc(center, ring, start, sweep, Self::RING, track);
        if self.fraction > 0.0 {
            let filled = sweep * self.fraction;
            ctx.stroke_arc(center, ring, start, filled, Self::RING, accent);
        }

        let face = match (self.enabled, self.dragging, self.hovered) {
            (false, ..) => 0.05,
            (_, true, _) => 0.18,
            (_, _, true) => 0.12,
            _ => 0.08,
        };
        let face = palette.text_primary().with_opacity(face);
        ctx.fill_circle(center, outside - 7.0, face);
        let angle = start + sweep * self.fraction;
        let pointer = if self.enabled {
            palette.text_primary()
        } else {
            palette.text_tertiary()
        };
        let far = outside - 11.5;
        let mark = Point::new(center.x + angle.cos() * far, center.y + angle.sin() * far);
        ctx.fill_circle(mark, 2.25, pointer);

        if self.focus_ring {
            let around = std::f32::consts::TAU;
            ctx.stroke_arc(center, outside + 2.5, 0.0, around, 2.0, palette.primary());
        }
    }
}

/// Words of several sizes with one mark, which can be moved to another word.
#[derive(View, Clone)]
#[view(body = content)]
struct SizePicker {
    chosen: State<usize>,
}

impl SizePicker {
    const SIZES: [(&str, f32); 4] = [
        ("Small", 12.0),
        ("Medium", 16.0),
        ("Large", 22.0),
        ("Extra large", 30.0),
    ];

    fn content(&self) -> impl View + Clone + use<> {
        let words = Self::SIZES.into_iter().enumerate().map(|(index, size)| {
            Text::new(size.0)
                .font_size(size.1)
                .padding_insets(EdgeInsets::new(10.0, 5.0, 10.0, 5.0))
                .selection_item(index)
        });
        FlowStack::new(words.collect::<Vec<_>>())
            .spacing(6.0)
            .alignment(Alignment::Center)
            .selection_mark(self.chosen.clone())
            .fill(SystemColor::Primary.with_opacity(0.22))
            .corner_radius(9.0)
            .accessibility_label("Text size")
    }
}

/// Asks the desktop or the browser for a notification and for attention.
#[derive(View, Clone)]
#[view(body = content)]
struct SystemServices {
    notified: State<String>,
    #[view(untracked)]
    width: f32,
}

impl SystemServices {
    fn content(&self) -> impl View + Clone + use<> {
        let notified = self.notified.clone();
        vstack![
            hstack![
                Button::new("Notify").on_click(move || {
                    let notified = notified.clone();
                    Notification::new("Widget Factory")
                        .body("This came from a button.")
                        .show()
                        .on_complete(move |shown| {
                            notified.set(match shown {
                                Ok(()) => String::from("The notification was sent."),
                                Err(error) => format!("Not shown: {error}"),
                            });
                        });
                }),
                Button::new("Ask for attention")
                    .on_click(|| {
                        after(Duration::from_secs(3), || request_attention("main")).detach()
                    })
                    .help("After three seconds, so that you can go elsewhere"),
            ]
            .spacing(8.0),
            Text::new(self.notified.get())
                .text_style(TextStyle::Callout)
                .tone(TextTone::Secondary)
                .line_limit(None)
                .frame_width(self.width)
                .content_alignment(Alignment::Leading),
        ]
        .spacing(6.0)
        .alignment(Alignment::Leading)
    }
}

/// All settings in one state; each control edits its part.
#[derive(Clone)]
struct Notifications {
    enabled: bool,
    sound: bool,
    badges: bool,
    volume: f32,
}

#[derive(View, Clone)]
#[view(body = content)]
struct SettingRow {
    title: &'static str,
    value: Binding<bool>,
}

impl SettingRow {
    fn content(&self) -> impl View + Clone + use<> {
        hstack![
            Toggle::new(self.value.clone()).accessibility_label(self.title),
            Text::new(self.title)
                .text_style(TextStyle::Callout)
                .tone(RowTone::current()),
        ]
        .spacing(8.0)
        .alignment(Alignment::Center)
    }
}

#[derive(View, Clone)]
#[view(body = content)]
struct NotificationSettings {
    #[view(untracked)]
    settings: State<Notifications>,
    enabled: Binding<bool>,
}

impl NotificationSettings {
    fn new(settings: &State<Notifications>) -> Self {
        Self {
            settings: settings.clone(),
            enabled: settings.bind(|settings| &mut settings.enabled),
        }
    }

    fn content(&self) -> impl View + Clone + use<> {
        let enabled = self.enabled.get();
        vstack![
            SettingRow {
                title: "Notifications",
                value: self.enabled.clone(),
            },
            vstack![
                SettingRow {
                    title: "Sound",
                    value: self.settings.bind(|settings| &mut settings.sound),
                },
                SettingRow {
                    title: "Badges",
                    value: self.settings.bind(|settings| &mut settings.badges),
                },
                Slider::new(self.settings.bind(|settings| &mut settings.volume))
                    .accessibility_label("Volume")
                    .frame_width(180.0),
            ]
            .spacing(8.0)
            .alignment(Alignment::Leading)
            .padding_insets(EdgeInsets::new(24.0, 0.0, 0.0, 0.0))
            .disabled(!enabled)
            .environment::<RowTone>(if enabled {
                TextTone::Primary
            } else {
                TextTone::Secondary
            }),
        ]
        .spacing(8.0)
        .alignment(Alignment::Leading)
    }
}

/// What the system or browser tells about the user. Reading it here is enough:
/// the panel is described again when a setting changes.
#[derive(View, Clone)]
#[view(body = content)]
struct SystemPanel {
    scheme: State<usize>,
    reduces_motion: State<bool>,
    moved: State<bool>,
}

impl SystemPanel {
    fn new() -> Self {
        Self {
            scheme: State::new(StateId::new(49), 0),
            reduces_motion: State::new(StateId::new(50), false),
            moved: State::new(StateId::new(51), false),
        }
    }

    /// The setting for the whole window. Light is the default.
    fn window<V: View + Clone>(&self, window: Window<V>) -> Window<V> {
        match self.scheme.get() {
            0 => window,
            1 => window.color_scheme(ColorScheme::Dark),
            _ => window.follow_system_color_scheme(),
        }
    }

    fn facts() -> String {
        let system = SystemPreferences::current();
        let or_unknown = |fact: Option<&str>| fact.unwrap_or("unknown").to_owned();
        let choose = |yes, no| move |is: bool| if is { yes } else { no };
        let languages = system.languages.join(", ");
        [
            (
                "Scheme",
                or_unknown(system.color_scheme.map(|scheme| match scheme {
                    ColorScheme::Light => "light",
                    ColorScheme::Dark => "dark",
                })),
            ),
            (
                "Motion",
                or_unknown(system.reduces_motion.map(choose("reduced", "full"))),
            ),
            (
                "Languages",
                or_unknown((!languages.is_empty()).then_some(&languages)),
            ),
            (
                "Week starts on",
                or_unknown(system.first_weekday.and_then(|day| {
                    let days = [
                        "Sunday",
                        "Monday",
                        "Tuesday",
                        "Wednesday",
                        "Thursday",
                        "Friday",
                        "Saturday",
                    ];
                    days.get(usize::from(day)).copied()
                })),
            ),
            (
                "Clock",
                or_unknown(
                    system
                        .uses_24_hour_clock
                        .map(choose("24 hours", "12 hours")),
                ),
            ),
        ]
        .map(|(name, fact)| format!("{name}: {fact}"))
        .join("\n")
    }

    fn content(&self) -> impl View + Clone + use<> {
        let moved = self.moved.clone();
        // It follows the system unless this asks for less.
        let reduces = self.reduces_motion.get() || ReduceMotion::current();
        vstack![
            Picker::new(self.scheme.clone())
                .options([(0, "Light"), (1, "Dark"), (2, "System")])
                .style(PickerStyle::Segmented)
                .label("Color scheme"),
            Text::new(Self::facts())
                .text_style(TextStyle::Callout)
                .tone(TextTone::Secondary),
            SettingRow {
                title: "Reduce motion here",
                value: self.reduces_motion.clone().into(),
            },
            hstack![
                Button::new("Move").on_click(move || moved.set(!moved.get())),
                Rectangle::new()
                    .fill(ColorPalette::current().primary())
                    .corner_radius(8.0)
                    .frame(28.0, 28.0)
                    .offset(if self.moved.get() { 90.0 } else { 0.0 }, 0.0)
                    .animation(
                        Animation::spring(Duration::from_millis(450), 0.7),
                        self.moved.get(),
                    ),
            ]
            .spacing(12.0)
            .alignment(Alignment::Center)
            .reduce_motion(reduces),
        ]
        .spacing(12.0)
        .alignment(Alignment::Leading)
    }
}

/// What an order form asks for.
#[derive(Clone)]
struct Order {
    size: usize,
    copies: u8,
    due: Date,
    receipt: bool,
    more: bool,
    note: String,
    password: String,
}

#[derive(View, Clone)]
#[view(body = content)]
struct OrderForm {
    #[view(untracked)]
    order: State<Order>,
    #[view(untracked)]
    toasts: State<Vec<Toast>>,
    #[view(untracked)]
    width: f32,
}

impl OrderForm {
    fn content(&self) -> impl View + Clone + use<> {
        let copies = self.order.bind(|order| &mut order.copies);
        let (order, toasts) = (self.order.clone(), self.toasts.clone());
        let field_width = (self.width - 24.0).min(240.0);
        vstack![
            Picker::new(self.order.bind(|order| &mut order.size))
                .options([(0, "Small"), (1, "Medium"), (2, "Large")])
                .style(PickerStyle::Segmented)
                .label("Size"),
            hstack![
                NumberField::new(copies.clone())
                    .range(1..=99)
                    .frame_width(56.0)
                    .accessibility_label("Copies"),
                Stepper::new(copies).range(1..=99),
                DatePicker::new(self.order.bind(|order| &mut order.due)).label("Due"),
            ]
            .spacing(8.0),
            Checkbox::new(
                "Send a receipt",
                self.order.bind(|order| &mut order.receipt)
            ),
            DisclosureGroup::new(
                "More",
                self.order.bind(|order| &mut order.more),
                vstack![
                    TextField::new(self.order.bind(|order| &mut order.note))
                        .placeholder("Note")
                        .frame_width(field_width),
                    TextField::new(self.order.bind(|order| &mut order.password))
                        .placeholder("Password")
                        .secure(true)
                        .frame_width(field_width),
                ]
                .spacing(8.0),
            ),
            Button::new("Order").on_click(move || {
                let copies = order.get().copies;
                toasts.update(|toasts| {
                    toasts.push(Toast::success(format!("Ordered {copies}")));
                });
            }),
        ]
        .spacing(10.0)
        .alignment(Alignment::Leading)
        .toasts(self.toasts.clone())
    }
}

/// The fields of a sign-in form, in the order in which Return visits them.
#[derive(Clone, Copy, PartialEq, Debug)]
enum SignInField {
    Name,
    Password,
}

/// Return goes on to the next field, and the button to the first empty one.
#[derive(Clone, Default)]
struct SignIn {
    name: State<String>,
    password: State<String>,
    focus: FocusState<SignInField>,
    toasts: State<Vec<Toast>>,
}

impl SignIn {
    fn form(&self, width: f32) -> impl View + Clone + use<> {
        let next = self.focus.clone();
        let (by_key, by_button) = (self.clone(), self.clone());
        vstack![
            TextField::new(self.name.clone())
                .placeholder("Name")
                .on_submit(move || next.set(SignInField::Password))
                .focused(self.focus.on(SignInField::Name))
                .frame_width(width),
            TextField::new(self.password.clone())
                .placeholder("Password")
                .secure(true)
                .on_submit(move || by_key.submit())
                .focused(self.focus.on(SignInField::Password))
                .frame_width(width),
            Button::new("Sign In").on_click(move || by_button.submit()),
        ]
        .spacing(8.0)
        .alignment(Alignment::Leading)
        .toasts(self.toasts.clone())
    }

    fn submit(&self) {
        if self.name.get().is_empty() {
            self.focus.set(SignInField::Name);
        } else if self.password.get().is_empty() {
            self.focus.set(SignInField::Password);
        } else {
            self.focus.set(None);
            let name = self.name.get();
            self.toasts
                .update(|toasts| toasts.push(Toast::success(format!("Signed in as {name}"))));
        }
    }
}

/// An entry of a calendar.
#[derive(Clone)]
struct Appointment {
    start: DateTime,
    reminder: Time,
    color: Color,
    /// The hours that suit.
    from: f32,
    to: f32,
}

#[derive(View, Clone)]
#[view(body = content)]
struct AppointmentForm {
    #[view(untracked)]
    appointment: State<Appointment>,
    #[view(untracked)]
    width: f32,
}

impl AppointmentForm {
    fn content(&self) -> impl View + Clone + use<> {
        let appointment = &self.appointment;
        let presets = [
            ("Red", Color::rgb(0xD9u8, 0x3Au8, 0x32u8)),
            ("Orange", Color::rgb(0xF0u8, 0x8Cu8, 0x1Eu8)),
            ("Green", Color::rgb(0x3Fu8, 0xA8u8, 0x5Bu8)),
            ("Blue", Color::rgb(0x2Fu8, 0x6Fu8, 0xDEu8)),
            ("Purple", Color::rgb(0x83u8, 0x4Cu8, 0xC4u8)),
        ];
        vstack![
            DateTimePicker::new(appointment.bind(|appointment| &mut appointment.start))
                .minute_step(5)
                .labels("Day", "Start"),
            hstack![
                TimePicker::new(appointment.bind(|appointment| &mut appointment.reminder))
                    .format(TimeFormat::english().twelve_hour(true))
                    .label("Reminder"),
                ColorPicker::new(appointment.bind(|appointment| &mut appointment.color))
                    .opacity(true)
                    .presets(presets)
                    .label("Color"),
            ]
            .spacing(8.0),
            RangeSlider::new(
                appointment.bind(|appointment| &mut appointment.from),
                appointment.bind(|appointment| &mut appointment.to),
            )
            .range(0.0..=24.0)
            .step(1.0)
            .minimum_distance(1.0)
            .labels("From", "To")
            .frame_width(self.width),
        ]
        .spacing(10.0)
        .alignment(Alignment::Leading)
    }
}

#[derive(Clone)]
pub(crate) struct WidgetFactory {
    viewport: State<Size>,
    page_width: State<f32>,
    slider_value: State<f32>,
    level: State<f32>,
    check_switch: State<bool>,
    toggle_on: State<bool>,
    toggle_off: State<bool>,
    sheet_shown: State<bool>,
    alert_shown: State<bool>,
    popover_shown: State<bool>,
    planets: State<Vec<Planet>>,
    planets_selected: State<BTreeSet<&'static str>>,
    notifications: State<Notifications>,
    cards: State<Vec<Card>>,
    dragged_card: State<Option<&'static str>>,
    dropped: State<Dropped>,
    square_at: State<Offset>,
    square_before: State<Offset>,
    square_marked: State<bool>,
    cut: State<Option<f32>>,
    notified: State<String>,
    order: State<Order>,
    sign_in: SignIn,
    appointment: State<Appointment>,
    toasts: State<Vec<Toast>>,
    query: State<String>,
    songs: State<Vec<&'static str>>,
    song: State<Option<usize>>,
    chosen_songs: State<BTreeSet<&'static str>>,
    choosing_songs: State<bool>,
    refreshing_songs: State<bool>,
    places: State<Vec<&'static str>>,
    open_places: State<BTreeSet<&'static str>>,
    place: State<Option<&'static str>>,
    text_size: State<usize>,
    text_value: State<String>,
    study_count: State<u32>,
    glass_quality: State<usize>,
    glass_lens: State<usize>,
    study_disabled_text: State<String>,
    study_disabled_toggle: State<bool>,
    study_disabled_selected: State<usize>,
    selected: State<usize>,
    split_layout: State<usize>,
    tab_bar_placement: State<usize>,
    text_document: State<TextDocument>,
    text_selection: State<TextSelection>,
    system: SystemPanel,
    samples: Samples,
    cube_canvas: SgfxCanvasHandle,
    cube_frame: State<Arc<SgfxCanvasFrame>>,
    cube_mesh: Arc<SgfxMesh>,
    cube_started_at: Instant,
    cube_revision: u64,
}

impl WidgetFactory {
    pub(crate) fn new() -> Self {
        let cube_mesh = cube_mesh();
        Self {
            viewport: State::new(StateId::new(29), Size::new(860.0, 560.0)),
            page_width: State::new(scarlet_ui::state::generate_state_id(), 500.0),
            slider_value: State::new(StateId::new(20), 0.42),
            level: State::new(StateId::new(129), -12.0),
            check_switch: State::new(StateId::new(130), true),
            toggle_on: State::new(StateId::new(21), true),
            toggle_off: State::new(StateId::new(33), false),
            sheet_shown: State::new(StateId::new(36), false),
            alert_shown: State::new(StateId::new(37), false),
            popover_shown: State::new(StateId::new(38), false),
            planets: State::new(StateId::new(39), PLANETS.to_vec()),
            planets_selected: State::new(StateId::new(40), BTreeSet::from(["Earth"])),
            notifications: State::new(
                StateId::new(41),
                Notifications {
                    enabled: true,
                    sound: true,
                    badges: false,
                    volume: 0.6,
                },
            ),
            cards: State::new(StateId::new(42), CARDS.to_vec()),
            dragged_card: State::new(StateId::new(43), None),
            dropped: State::new(StateId::new(67), Dropped::default()),
            square_at: State::new(StateId::new(126), Offset::new(0.0, 0.0)),
            square_before: State::new(StateId::new(127), Offset::new(0.0, 0.0)),
            square_marked: State::new(StateId::new(128), false),
            cut: State::new(StateId::new(131), None),
            notified: State::new(StateId::new(68), String::new()),
            sign_in: SignIn::default(),
            order: State::new(
                StateId::new(44),
                Order {
                    size: 1,
                    copies: 2,
                    due: Date::new(2027, 3, 1).unwrap(),
                    receipt: true,
                    more: false,
                    note: String::new(),
                    password: String::new(),
                },
            ),
            appointment: State::new(
                StateId::new(60),
                Appointment {
                    start: DateTime::new(
                        Date::new(2027, 3, 1).unwrap(),
                        Time::new(9, 30, 0).unwrap(),
                    ),
                    reminder: Time::new(8, 0, 0).unwrap(),
                    color: Color::rgb(0x2Fu8, 0x6Fu8, 0xDEu8),
                    from: 9.0,
                    to: 17.0,
                },
            ),
            toasts: State::new(StateId::new(45), Vec::new()),
            query: State::new(StateId::new(46), String::new()),
            songs: State::new(StateId::new(47), SONGS.to_vec()),
            song: State::new(StateId::new(48), Some(0)),
            chosen_songs: State::new(StateId::new(61), BTreeSet::from(["Overture"])),
            choosing_songs: State::new(StateId::new(62), false),
            refreshing_songs: State::new(StateId::new(66), false),
            places: State::new(StateId::new(65), vec!["Earth", "Moon"]),
            open_places: State::new(StateId::new(63), BTreeSet::from(["Earth", "Europe"])),
            place: State::new(StateId::new(64), Some("Lisbon")),
            text_size: State::new(scarlet_ui::state::generate_state_id(), 1),
            text_value: State::new(StateId::new(22), String::from("Factory text field")),
            selected: State::new(StateId::new(23), 1usize),
            study_count: State::new(StateId::new(30), 0),
            glass_quality: State::new(StateId::new(34), 2),
            glass_lens: State::new(StateId::new(125), 0),
            study_disabled_text: State::new(StateId::new(31), String::from("Project name")),
            study_disabled_toggle: State::new(StateId::new(35), false),
            study_disabled_selected: State::new(StateId::new(32), 0),
            split_layout: State::new(StateId::new(27), 0usize),
            tab_bar_placement: State::new(StateId::new(28), 0usize),
            text_document: State::new(
                StateId::new(24),
                TextDocument::from_str(
                    "# Hello TextView\n\nEdit headings and TODO markers.\n\n- Item 1\n- Item 2\n- Item 3\n",
                ),
            ),
            text_selection: State::new(StateId::new(25), TextSelection::collapsed(0)),
            system: SystemPanel::new(),
            samples: Samples::new(),
            cube_canvas: SgfxCanvasHandle::new(),
            cube_frame: State::new(StateId::new(26), cube_frame(0, 0.0, Arc::clone(&cube_mesh))),
            cube_mesh,
            cube_started_at: Instant::now(),
            cube_revision: 0,
        }
    }

    // One model for every platform; Web chooses an in-canvas presentation.
    fn menu_model(&self) -> MenuBarModel {
        let reset_slider = self.slider_value.clone();
        let reset_toggle = self.toggle_on.clone();
        let toggle = self.toggle_on.clone();
        let low = self.slider_value.clone();
        let high = self.slider_value.clone();
        let text = self.text_value.clone();
        MenuBarModel::new(vec![
            MenuItemModel::new("factory", "Factory").children(vec![
                MenuEntry::Item(
                    MenuItemModel::new("reset", "Reset controls")
                        .enabled(self.slider_value.get() != 0.42 || !self.toggle_on.get())
                        .on_activate(Arc::new(move || {
                            reset_slider.set(0.42);
                            reset_toggle.set(true);
                        })),
                ),
                MenuEntry::Separator,
                MenuEntry::Item(
                    MenuItemModel::new("unavailable", "Unavailable action").enabled(false),
                ),
            ]),
            MenuItemModel::new("view", "View").children(vec![MenuEntry::Item(
                MenuItemModel::new("toggle", "Toggle enabled")
                    .checked(self.toggle_on.get())
                    .on_activate(Arc::new(move || toggle.set(!toggle.get()))),
            )]),
            MenuItemModel::new("tools", "Tools").children(vec![
                MenuEntry::Item(MenuItemModel::new("slider", "Slider preset").children(vec![
                    MenuEntry::Item(MenuItemModel::new("quarter", "25 percent")
                        .on_activate(Arc::new(move || low.set(0.25)))),
                    MenuEntry::Item(MenuItemModel::new("three_quarters", "75 percent")
                        .on_activate(Arc::new(move || high.set(0.75)))),
                ])),
                // Kept visible/clickable, but Web must not steal the browser's
                // address-bar shortcut merely because an app lists it here.
                MenuEntry::Item(
                    MenuItemModel::new("sample_text", "Set sample text")
                        .shortcut("Ctrl+L")
                        .on_activate(Arc::new(move || {
                            text.set(String::from("Menu action worked"))
                        })),
                ),
            ]),
        ])
    }

    const SIDEBAR_WIDTH: f32 = 174.0;
    const MIN_CONTENT_WIDTH: f32 = 360.0;

    fn content_width(&self) -> f32 {
        self.page_width.get()
    }
    fn stacked_rows(&self) -> bool {
        self.content_width() < 560.0
    }
    fn page_padding(&self) -> f32 {
        if self.stacked_rows() { 16.0 } else { 24.0 }
    }
    fn row_width(&self) -> f32 {
        (self.content_width() - self.page_padding() * 2.0).max(0.0)
    }
    fn control_width(&self) -> f32 {
        (self.row_width() - if self.stacked_rows() { 0.0 } else { 168.0 }).max(0.0)
    }
    fn demo_width(&self, preferred: f32) -> f32 {
        self.control_width().min(preferred)
    }

    fn scroll_page<V: View + Clone>(&self, content: V) -> impl View + Clone + use<V> {
        let width = self.page_width.clone();
        // The page owns the same opaque surface as its Window, so its static
        // glass and backdrop can be retained together as one scroll layer.
        let page = FactoryPageLayout
            .children((content,))
            .background(SystemColor::WindowBackground);
        ScrollView::new(page).vertical().on_geometry_change(
            |g| {
                let i = g.safe_area_insets();
                (g.size().width - i.left - i.right).max(0.)
            },
            move |w| width.set(w),
        )
    }

    fn row<V: View + Clone>(&self, name: &str, control: V) -> impl View + Clone + use<V> {
        self.row_aligned(name, control, Alignment::Center)
    }

    fn row_top<V: View + Clone>(&self, name: &str, control: V) -> impl View + Clone + use<V> {
        self.row_aligned(name, control, Alignment::Top)
    }

    fn row_aligned<V: View + Clone>(
        &self,
        name: &str,
        control: V,
        alignment: Alignment,
    ) -> impl View + Clone + use<V> {
        let label = Text::new(name.to_owned()).text_style(TextStyle::Callout);
        if self.stacked_rows() {
            Either::A(
                vstack![label, control]
                    .spacing(8.0)
                    .alignment(Alignment::Leading)
                    .frame_width(self.row_width())
                    .content_alignment(Alignment::Leading),
            )
        } else {
            Either::B(
                hstack![
                    label
                        .frame_width(150.0)
                        .content_alignment(Alignment::Leading),
                    control
                ]
                .spacing(18.0)
                .alignment(alignment)
                .frame_width(self.row_width())
                .content_alignment(Alignment::Leading),
            )
        }
    }

    fn button(&self) -> impl View + Clone + use<> {
        Button::new("Factory Button")
    }

    fn modals(&self) -> impl View + Clone + use<> {
        let (open, ask) = (self.sheet_shown.clone(), self.alert_shown.clone());
        let (done, name) = (self.sheet_shown.clone(), self.text_value.clone());
        let cleared = self.text_value.clone();
        let (more, value) = (self.popover_shown.clone(), self.text_value.clone());
        hstack![
            Button::new("Edit...")
                .on_click(move || open.set(true))
                .sheet(self.sheet_shown.clone(), move || {
                    let done = done.clone();
                    vstack![
                        Text::new("Edit the text").text_style(TextStyle::Title),
                        TextField::new(name.clone()).frame_width(280.0),
                        Button::new("Done")
                            .on_click(move || done.set(false))
                            .frame_width(280.0),
                    ]
                    .spacing(14.0)
                    .padding(24.0)
                })
                .presentation_label("Edit the text"),
            Button::new("Clear...")
                .on_click(move || ask.set(true))
                .alert(
                    self.alert_shown.clone(),
                    Alert::new("Clear the text?")
                        .message("This cannot be undone.")
                        .button(AlertButton::cancel("Cancel"))
                        .button(AlertButton::destructive("Clear", move || {
                            cleared.set(String::new())
                        })),
                )
                .help("Empty the text, after asking"),
            Button::new("Rename...")
                .on_click(move || more.set(true))
                .popover(self.popover_shown.clone(), move || {
                    TextField::new(value.clone())
                        .frame_width(180.0)
                        .padding(12.0)
                })
                .presentation_label("Rename the text")
                .help("Change the text in place"),
        ]
        .spacing(8.0)
    }

    fn table(&self) -> impl View + Clone + use<> {
        Table::new(
            self.planets.clone(),
            |planet: &Planet| planet.name,
            [
                TableColumn::text("Name", |planet: &Planet| planet.name)
                    .sort_by_key(|planet| planet.name),
                TableColumn::text("Kind", |planet: &Planet| planet.kind)
                    .sort_by_key(|planet| planet.kind),
                TableColumn::text("Radius", |planet: &Planet| {
                    format!("{} km", planet.radius_km)
                })
                .sort_by_key(|planet| planet.radius_km)
                .alignment(Alignment::Trailing)
                .width(104.0),
                TableColumn::text("Moons", |planet: &Planet| planet.moons.to_string())
                    .sort_by_key(|planet| planet.moons)
                    .alignment(Alignment::Trailing)
                    .width(76.0),
            ],
        )
        .multiple_selection(self.planets_selected.clone())
        .accessibility_label("Planets")
        .frame(self.demo_width(420.0), 170.0)
    }

    fn song_list(&self) -> impl View + Clone + use<> {
        let width = self.demo_width(240.0);
        let (removed, restored) = (self.songs.clone(), self.songs.clone());
        let songs = ListView::new(
            self.songs.clone(),
            self.song.clone(),
            30.0,
            move |_, song, selected| {
                let songs = removed.clone();
                let remove = move || songs.update(|songs| songs.retain(|other| *other != song));
                let color = if selected.is_some() {
                    ColorPalette::current().primary().with_opacity(0.14)
                } else {
                    Color::TRANSPARENT
                };
                Text::new(song)
                    .padding(6.0)
                    .frame(width, 30.0)
                    .content_alignment(Alignment::Leading)
                    .background(color)
                    .clip_radius(6.0)
                    .swipe_actions(
                        SwipeActions::new()
                            .trailing([SwipeAction::new("Remove", remove).destructive()])
                            .full_swipe(true),
                    )
                    .key(song)
            },
        )
        .multiple_selection(self.chosen_songs.clone(), |song| *song)
        .selecting(self.choosing_songs.clone())
        .reorderable(true)
        // The check box below ends it.
        .refreshable(self.refreshing_songs.clone(), move || {
            restored.set(SONGS.to_vec());
        });
        vstack![
            songs.frame(width, 150.0),
            Checkbox::new("Select by tapping", self.choosing_songs.clone()),
            Checkbox::new("Refreshing", self.refreshing_songs.clone()),
        ]
        .spacing(8.0)
        .alignment(Alignment::Leading)
    }

    fn tree(&self) -> impl View + Clone + use<> {
        TreeView::new(
            self.places.clone(),
            |place: &&'static str| *place,
            self.open_places.clone(),
            |place| places_in(place),
            |place| Text::new(*place),
        )
        .selection(self.place.clone())
        .accessibility_label("Places")
        .frame(self.demo_width(240.0), 170.0)
    }

    fn text_field(&self) -> impl View + Clone + use<> {
        TextField::new(self.text_value.clone())
            .placeholder("Enter value")
            .frame_width(self.demo_width(320.0))
    }

    fn slider(&self) -> impl View + Clone + use<> {
        Slider::new(self.slider_value.clone())
            .min(0.0)
            .max(1.0)
            .accessibility_label("Slider")
            .frame_width(self.demo_width(320.0))
    }

    fn toggle(&self) -> impl View + Clone + use<> {
        hstack![
            hstack![
                Toggle::new(self.toggle_off.clone()).accessibility_label("First toggle"),
                Text::new(if self.toggle_off.get() { "On" } else { "Off" })
                    .reserve_width_for(["Off", "On"])
                    .text_style(TextStyle::Callout)
                    .tone(TextTone::Secondary),
            ]
            .spacing(8.0)
            .alignment(Alignment::Center),
            hstack![
                Toggle::new(self.toggle_on.clone()).accessibility_label("Second toggle"),
                Text::new(if self.toggle_on.get() { "On" } else { "Off" })
                    .reserve_width_for(["Off", "On"])
                    .text_style(TextStyle::Callout)
                    .tone(TextTone::Secondary),
            ]
            .spacing(8.0)
            .alignment(Alignment::Center),
        ]
        .spacing(28.0)
        .alignment(Alignment::Center)
    }

    fn progress(&self) -> impl View + Clone + use<> {
        ProgressView::new(0.68).frame_width(self.demo_width(320.0))
    }

    fn gauges(&self) -> impl View + Clone + use<> {
        let gauge = |value: f32, label: &str| {
            Gauge::new(value)
                .range(0.0..=100.0)
                .label(label)
                .value_text(format!("{value:.0}%"))
        };
        let bands = |gauge: Gauge| {
            gauge
                .band(0.0..=60.0, SystemColor::Success)
                .band(60.0..=85.0, SystemColor::Warning)
                .band(85.0..=100.0, SystemColor::Error)
        };
        vstack![
            bands(gauge(68.0, "Disk")).frame_width(self.demo_width(320.0)),
            hstack![
                gauge(42.0, "Memory").style(GaugeStyle::Circular),
                bands(gauge(91.0, "Processor")).style(GaugeStyle::Circular),
            ]
            .spacing(20.0),
        ]
        .spacing(16.0)
        .alignment(Alignment::Leading)
    }

    fn knobs(&self) -> impl View + Clone + use<> {
        let knob = |enabled| LevelKnob {
            level: self.level.clone(),
            enabled,
        };
        hstack![knob(true), knob(false)].spacing(16.0)
    }

    fn styled_buttons(&self) -> impl View + Clone + use<> {
        hstack![
            Button::new("Play")
                .icon(Icon::PlayerPlay)
                .icon_size(IconSize::Small)
                .icon_style(IconStyle::filled())
                .button_style(FlatButton::Filled),
            hstack![Button::new("Shuffle"), Button::new("Save").enabled(false)]
                .spacing(2.0)
                .button_style(FlatButton::Tinted),
        ]
        .spacing(2.0)
        // Room for the focus ring stands out to the left.
        .offset(-4.0, 0.0)
    }

    fn styled_toggles(&self) -> impl View + Clone + use<> {
        let toggle = Toggle::new(self.check_switch.clone());
        hstack![
            toggle.clone().accessibility_label("Own style"),
            toggle
                .enabled(false)
                .accessibility_label("Own style, disabled"),
        ]
        .spacing(8.0)
        .offset(-4.0, 0.0)
        .toggle_style(CheckSwitch)
    }

    fn badges(&self) -> impl View + Clone + use<> {
        // They stand out of their views at the top and on the right.
        hstack![
            Button::new("Inbox").badge(Badge::count(3).label("3 unread messages")),
            IconView::new(Icon::Home).size(IconSize::Medium).badge(120),
            IconView::new(Icon::Settings)
                .size(IconSize::Medium)
                .badge(true),
        ]
        .spacing(28.0)
        .padding(6.0)
    }

    fn select(&self) -> impl View + Clone + use<> {
        Select::new(
            vec![
                String::from("Compact"),
                String::from("Regular"),
                String::from("Expanded"),
            ],
            self.selected.clone(),
        )
        .width(self.demo_width(260.0))
    }

    fn rectangle(&self) -> impl View + Clone + use<> {
        Rectangle::new()
            .fill(AdaptiveColor::new(
                Color::rgb(235, 242, 255),
                Color::rgb(38, 50, 78),
            ))
            .corner_radius(8.0)
            .border(1.0, Color::rgb(105, 135, 210))
            .frame(self.demo_width(220.0), 28.0)
    }

    fn drawings(&self) -> impl View + Clone + use<> {
        FlowStack::new((
            ring(&self.slider_value),
            chart([0.3, 0.45, 0.4, 0.7, 0.55, 0.62, 0.9, 0.78]),
            Slider::new(self.slider_value.clone())
                .min(0.0)
                .max(1.0)
                .accessibility_label("Part of the ring")
                .frame_width(120.0),
        ))
        .spacing(16.0)
        .alignment(Alignment::Center)
    }

    fn divider(&self) -> impl View + Clone + use<> {
        Divider::new().frame(self.demo_width(220.0), 1.0)
    }

    fn sgfx_cube(&self) -> impl View + Clone + use<> {
        SgfxCanvas::from_state(
            self.cube_canvas,
            self.demo_width(320.0),
            220.0,
            self.cube_frame.clone(),
        )
    }

    fn text_view(&self) -> impl View + Clone + use<> {
        let document = self.text_document.get();
        let (headings, diagnostics) = text_decorations(&document.as_str());
        TextView::with_document(self.text_document.clone(), self.text_selection.clone())
            .placeholder("Type something...")
            .text_spans(headings)
            .diagnostic_spans(diagnostics)
            .font_size(14.0)
            .padding(8.0)
            .frame(self.demo_width(320.0), 200.0)
    }

    fn scroll_view(&self) -> impl View + Clone + use<> {
        ScrollView::new(
            vstack! {
                Text::new("ScrollView content").font_size(16.0),
                hstack![Text::new("Track 01").frame_width(150.0).content_alignment(Alignment::Leading), ProgressView::new(0.20).frame(260.0, 18.0)].spacing(18.0),
                hstack![Text::new("Track 02").frame_width(150.0).content_alignment(Alignment::Leading), ProgressView::new(0.42).frame(260.0, 18.0)].spacing(18.0),
                hstack![Text::new("Track 03").frame_width(150.0).content_alignment(Alignment::Leading), ProgressView::new(0.64).frame(260.0, 18.0)].spacing(18.0),
                hstack![Text::new("Track 04").frame_width(150.0).content_alignment(Alignment::Leading), ProgressView::new(0.82).frame(260.0, 18.0)].spacing(18.0),
                hstack![Text::new("Track 05").frame_width(150.0).content_alignment(Alignment::Leading), ProgressView::new(0.34).frame(260.0, 18.0)].spacing(18.0),
                hstack![Text::new("Track 06").frame_width(150.0).content_alignment(Alignment::Leading), ProgressView::new(0.56).frame(260.0, 18.0)].spacing(18.0),
                hstack![Text::new("Track 07").frame_width(150.0).content_alignment(Alignment::Leading), ProgressView::new(0.74).frame(260.0, 18.0)].spacing(18.0),
                hstack![Text::new("Track 08").frame_width(150.0).content_alignment(Alignment::Leading), ProgressView::new(0.12).frame(260.0, 18.0)].spacing(18.0),
            }
            .spacing(8.0)
            .alignment(Alignment::Leading)
            .padding(12.0),
        )
        .both_axes()
        .content_size(520.0, 360.0)
        .scrollbar_visibility(ScrollbarVisibility::Always)
        .frame(self.demo_width(320.0), 160.0)
    }

    fn horizontal_scroll_view(&self) -> impl View + Clone + use<> {
        ScrollView::new(
            hstack! {
                Text::new("Clip 01").frame(120.0, 40.0),
                Text::new("Clip 02").frame(120.0, 40.0),
                Text::new("Clip 03").frame(120.0, 40.0),
                Text::new("Clip 04").frame(120.0, 40.0),
            }
            .spacing(8.0)
            .padding(8.0),
        )
        .horizontal()
        .content_size(560.0, 64.0)
        .frame(self.demo_width(240.0), 64.0)
    }

    fn vertical_scroll_view(&self) -> impl View + Clone + use<> {
        ScrollView::new(
            vstack! {
                Text::new("Row 01"),
                Text::new("Row 02"),
                Text::new("Row 03"),
                Text::new("Row 04"),
                Text::new("Row 05"),
                Text::new("Row 06"),
                Text::new("Row 07"),
                Text::new("Row 08"),
            }
            .spacing(8.0)
            .padding(8.0),
        )
        .vertical()
        .content_size(160.0, 240.0)
        .frame(self.demo_width(160.0), 96.0)
    }

    fn split_view(&self) -> impl View + Clone + use<> {
        let selection = self.split_layout.get();
        let (axis, axis_policy) = split_layout_for_selection(selection);
        let (min_first, min_second) = split_minimum_extents_for_selection(selection);
        SplitView::new(
            Text::new("Track List")
                .font_size(13.0)
                .padding(10.0)
                .background(SystemColor::BackgroundTertiary),
            Text::new("Arrange")
                .font_size(13.0)
                .padding(10.0)
                .background(SystemColor::BackgroundSecondary),
        )
        .fraction(0.34)
        .min_first(min_first)
        .min_second(min_second)
        .axis(axis)
        .axis_policy(axis_policy)
        .adaptive_stack_narrow_width(420.0)
        .frame(self.demo_width(320.0), 160.0)
    }

    fn split_layout_select(&self) -> impl View + Clone + use<> {
        Select::new(
            vec![
                String::from("Horizontal"),
                String::from("Vertical"),
                String::from("Automatic"),
            ],
            self.split_layout.clone(),
        )
        .width(self.demo_width(220.0))
    }

    fn tab_view(&self) -> impl View + Clone + use<> {
        TabView::new(vec![
            TabItem::new("Mixer", || {
                hstack! {
                    Text::new("Ch 1").alignment(Alignment::Center).frame(72.0, 32.0),
                    Text::new("Ch 2").alignment(Alignment::Center).frame(72.0, 32.0),
                    Text::new("Master").alignment(Alignment::Center).frame(72.0, 32.0),
                }
                .spacing(8.0)
                .padding(12.0)
                .alignment(Alignment::Top)
            }),
            TabItem::new("Editor", || {
                vstack! {
                    Text::new("Region Inspector").font_size(13.0),
                    ProgressView::new(0.52).frame(220.0, 18.0),
                }
                .spacing(10.0)
                .padding(12.0)
                .alignment(Alignment::Top)
            })
            .badge(3),
        ])
        .tab_bar_placement(tab_bar_placement_for_selection(
            self.tab_bar_placement.get(),
        ))
        .frame(self.demo_width(320.0), 112.0)
    }

    fn tab_bar_placement_select(&self) -> impl View + Clone + use<> {
        Select::new(
            vec![
                String::from("Top"),
                String::from("Bottom"),
                String::from("Automatic"),
            ],
            self.tab_bar_placement.clone(),
        )
        .width(self.demo_width(220.0))
    }

    fn configurable_layouts(&self) -> impl View + Clone + use<> {
        // The ordinary layout gallery should show TabView itself. The colored
        // material stress scene belongs to Controls, not behind tab content.
        vstack! {
            self.row("Split layout", self.split_layout_select()),
            self.row_top("SplitView", self.split_view()),
            self.row("Tab bar", self.tab_bar_placement_select()),
            self.row_top("TabView", self.tab_view()),
        }
        .spacing(16.0)
        .alignment(Alignment::Leading)
    }

    fn page_header(title: &'static str, icon: Icon) -> NavigationHeader {
        NavigationHeader::toolbar(move || {
            hstack![
                IconView::new(icon).size(IconSize::Medium),
                Text::new(title).text_style(TextStyle::Headline),
                Spacer::new(),
            ]
            .spacing(10.0)
        })
    }

    fn navigation(&self) -> NavigationView<[NavigationLink; 4]> {
        let overview = self.clone();
        let controls = self.clone();
        let inputs = self.clone();
        let display = self.clone();
        scarlet_ui::navigation! {
            NavigationLink::new("Overview", move || overview.overview_page())
                .icon(Icon::Home)
                .custom_header(Self::page_header("Widget Factory", Icon::Home)),
            NavigationLink::new("Controls", move || controls.controls_page())
                .icon(Icon::Adjustments)
                .custom_header(Self::page_header("Controls", Icon::Adjustments)),
            NavigationLink::new("Inputs", move || inputs.inputs_page())
                .icon(Icon::FileText)
                .custom_header(Self::page_header("Inputs", Icon::FileText)),
            NavigationLink::new("Display", move || display.display_page())
                .icon(Icon::Photo)
                .custom_header(Self::page_header("Display", Icon::Photo)),
        }
        .presentation(NavigationPresentation::Automatic)
        .floating_bar_bottom_overlap(if cfg!(target_arch = "wasm32") {
            12.0
        } else {
            0.0
        })
        .shows_icons(true)
        .sidebar_width(Self::SIDEBAR_WIDTH)
        .minimum_content_size(Size::new(Self::MIN_CONTENT_WIDTH, 0.0))
        // ScrollView consumes this reservation once; do not add page top insets.
    }

    fn overview_page(&self) -> impl View + Clone + use<> {
        let content = vstack! {
            Text::new("Native controls and Bubble Glass.").text_style(TextStyle::Callout).tone(TextTone::Secondary),
            self.row_top("System", self.system.clone()),
            self.row("ProgressView", self.progress()),
            self.row("Rectangle", self.rectangle()),
            self.row("Divider", self.divider()),
            self.row_top("ScrollView both", self.scroll_view()),
            self.configurable_layouts(),
        }
        .spacing(16.0)
        .alignment(Alignment::Leading)
        .padding(self.page_padding());
        self.scroll_page(content)
    }

    // Trial surface: real stock controls, not a separate skin or HTML specimen.
    fn control_study(&self) -> impl View + Clone + use<> {
        let width = self.row_width().min(760.0);
        let count = self.study_count.clone();
        let button = vstack![
            Text::new("Action").text_style(TextStyle::Callout),
            Button::new("Save changes")
                .on_click(move || count.update(|value| *value += 1))
                .frame_width(130.0),
        ]
        .spacing(8.0)
        .alignment(Alignment::Leading);
        let field = vstack![
            Text::new("Project name").text_style(TextStyle::Callout),
            TextField::new(self.text_value.clone())
                .placeholder("Untitled project")
                .frame_width(if width < 550.0 {
                    width
                } else {
                    (width - 170.0) * 0.6
                }),
        ]
        .spacing(8.0)
        .alignment(Alignment::Leading);
        let select = vstack![
            Text::new("Density").text_style(TextStyle::Callout),
            Select::new(
                vec![
                    String::from("Compact"),
                    String::from("Regular"),
                    String::from("Expanded")
                ],
                self.selected.clone()
            )
            .style(SelectStyle::Menu)
            .width(if width < 550.0 {
                width
            } else {
                (width - 170.0) * 0.4
            }),
        ]
        .spacing(8.0)
        .alignment(Alignment::Leading);
        let controls = if width < 550.0 {
            Either::A(
                vstack![button, field, select]
                    .spacing(20.0)
                    .alignment(Alignment::Leading),
            )
        } else {
            Either::B(
                hstack![button.frame_width(130.0), field, select]
                    .spacing(20.0)
                    .alignment(Alignment::Top),
            )
        };
        vstack![
            Text::new("Buttons, inputs and menus with a shared material.")
                .text_style(TextStyle::Callout)
                .tone(TextTone::Secondary),
            hstack![
                Text::new("Glass quality").text_style(TextStyle::Callout),
                Select::new(
                    vec![
                        String::from("Tint only"),
                        String::from("Frosted"),
                        String::from("Refractive")
                    ],
                    self.glass_quality.clone()
                )
                .width(160.0)
                .on_change(|index| set_glass_quality(match index {
                    0 => GlassQuality::TintOnly,
                    1 => GlassQuality::Frosted,
                    _ => GlassQuality::Refractive,
                })),
            ]
            .spacing(12.0),
            hstack![
                Text::new("Lens of a held tab").text_style(TextStyle::Callout),
                Select::new(
                    vec![String::from("Drop"), String::from("Soap bubble")],
                    self.glass_lens.clone()
                )
                .width(160.0)
                .on_change(|index| set_glass_lens(match index {
                    0 => GlassLens::Drop,
                    _ => GlassLens::SoapBubble,
                })),
            ]
            .spacing(12.0),
            ZStack::new((
                MaterialBackdrop {
                    phase: (self.study_count.get() % 3) as usize
                }
                .frame(width, if width < 550.0 { 300.0 } else { 140.0 }),
                controls,
            )),
            Text::new(format!(
                "Saved {} times. Save again to change the real backdrop behind the glass.",
                self.study_count.get()
            ))
            .monospaced_digits()
            .text_style(TextStyle::Callout)
            .tone(TextTone::Secondary),
            Divider::new().frame(width, 1.0),
            self.row_top(
                "Disabled",
                vstack![
                    Button::new("Save changes").enabled(false),
                    Toggle::new(self.study_disabled_toggle.clone()).enabled(false),
                    Slider::new(self.slider_value.clone())
                        .enabled(false)
                        .frame(self.demo_width(280.0), 26.0),
                    TextField::new(self.study_disabled_text.clone())
                        .enabled(false)
                        .frame_width(self.demo_width(280.0)),
                    Select::new(
                        vec![String::from("Unavailable")],
                        self.study_disabled_selected.clone()
                    )
                    .enabled(false)
                    .style(SelectStyle::Menu)
                    .width(self.demo_width(280.0)),
                ]
                .spacing(12.0)
                .alignment(Alignment::Leading)
            ),
        ]
        .spacing(24.0)
        .alignment(Alignment::Leading)
    }

    fn controls_page(&self) -> impl View + Clone + use<> {
        let content = vstack! {
            self.control_study(),
            Divider::new().frame(self.row_width(), 1.0),
            Text::new("Other controls").text_style(TextStyle::Headline),
            self.row("Button", self.button()),
            self.more_controls(),
            self.row("Toggle", self.toggle()),
            self.row("Slider", self.slider()),
            self.row("ProgressView", self.progress()),
            self.row_top("Gauge", self.gauges()),
            self.row("Badge", self.badges()),
            self.row("Custom knob", self.knobs()),
            self.row("Custom button", self.styled_buttons()),
            self.row("Custom toggle", self.styled_toggles()),
        }
        .spacing(16.0)
        .alignment(Alignment::Leading)
        .padding(self.page_padding());
        self.scroll_page(content)
    }

    fn inputs_page(&self) -> impl View + Clone + use<> {
        let content = vstack! {
            self.row("TextField", self.text_field()),
            self.row("Select", self.select()),
            self.row("Slider", self.slider()),
            self.row_top("TextView", self.text_view()),
            self.row_top("Table", self.table()),
            self.row(
                "SearchField",
                SearchField::new(self.query.clone())
                    .placeholder("Search")
                    .frame_width(self.demo_width(320.0)),
            ),
            self.row_top(
                "Form",
                OrderForm {
                    order: self.order.clone(),
                    toasts: self.toasts.clone(),
                    width: self.demo_width(320.0),
                },
            ),
            self.row_top("Focus", self.sign_in.form(self.demo_width(240.0))),
            self.row_top(
                "Times, colors, ranges",
                AppointmentForm {
                    appointment: self.appointment.clone(),
                    width: self.demo_width(320.0),
                },
            ),
            self.row_top("List", self.song_list()),
            self.row_top("Tree", self.tree()),
            self.row("Sheet, alert, popover", self.modals()),
            self.row_top(
                "Drag and drop",
                Board {
                    cards: self.cards.clone(),
                    dragged: self.dragged_card.clone(),
                    width: self.demo_width(480.0),
                },
            ),
            self.row_top(
                "Gestures",
                MovableSquare {
                    at: self.square_at.clone(),
                    before: self.square_before.clone(),
                    marked: self.square_marked.clone(),
                    width: self.demo_width(320.0),
                },
            ),
            self.row(
                "Pointer and keys",
                CutStrip {
                    cut: self.cut.clone(),
                    width: self.demo_width(320.0),
                },
            ),
            self.row_top(
                "Files from outside",
                DropArea {
                    dropped: self.dropped.clone(),
                    width: self.demo_width(320.0),
                },
            ),
            self.row_top(
                "System",
                SystemServices {
                    notified: self.notified.clone(),
                    width: self.demo_width(320.0),
                },
            ),
            self.row_top("Settings", NotificationSettings::new(&self.notifications)),
            self.more_inputs(),
        }
        .spacing(16.0)
        .alignment(Alignment::Leading)
        .padding(self.page_padding());
        self.scroll_page(content)
    }

    // These come before the other controls of the page: the browser test looks
    // for the toggle at its end, where nothing else may move.
    fn more_controls(&self) -> impl View + Clone + use<> {
        let samples = &self.samples;
        let width = self.demo_width(320.0);
        vstack![
            self.row("Spinner", Samples::spinners()),
            self.row_top("Button styles", samples.button_styles()),
            self.row("Toasts", samples.toasts()),
            self.row("Popover styles", samples.popover_styles()),
            self.row("Context menu", samples.context_menu(width)),
            self.row("Hover", samples.hover(width)),
        ]
        .spacing(16.0)
        .alignment(Alignment::Leading)
    }

    fn more_inputs(&self) -> impl View + Clone + use<> {
        let samples = &self.samples;
        let width = self.demo_width(320.0);
        vstack![
            self.row_top("Choices", samples.choices()),
            self.row("Decimals", samples.decimals()),
            self.row_top("Calendar", samples.calendar()),
            self.row_top("Grid", samples.grid(self.demo_width(420.0))),
            self.row_top("List with sections", samples.sections(width)),
            self.row_top("TextView, code", samples.code(self.demo_width(420.0))),
            self.row_top("Focus and keys", samples.board()),
            self.row_top("Keyboard shortcut", samples.shortcut()),
            self.row_top("File dialog", samples.file_dialogs(width)),
        ]
        .spacing(16.0)
        .alignment(Alignment::Leading)
    }

    fn more_display(&self) -> impl View + Clone + use<> {
        let samples = &self.samples;
        let width = self.demo_width(320.0);
        vstack![
            self.row_top("TabView, simple", Samples::simple_tabs(width)),
            self.row_top("TabPane", samples.tab_pane(width)),
            self.row_top("ContentShell", Samples::shell(width)),
            self.row_top("LazyVStack", Samples::lazy_stack(width)),
            self.row_top("Scroll to a row", samples.scroll_to(width)),
            self.row_top("FlowStack", Samples::tags(width)),
            self.row_top("Own layout", samples.own_layout()),
            self.row("GeometryReader", Samples::geometry_reader(width)),
            self.row("Divider, vertical", Samples::vertical_dividers()),
            self.row_top("Text options", Samples::text_options(width)),
            self.row_top("TextGrid", samples.terminal()),
            self.row_top("Image fit", Samples::image_fits()),
            self.row_top("Image loading", Samples::image_loading()),
            self.row_top("Clip", Samples::clips()),
            self.row_top("Scale and rotation", samples.effects()),
            self.row_top("Transition", samples.transitions()),
            self.row_top("Animation", samples.curves(width)),
            self.row_top("CanvasView", Samples::pixels()),
            self.row_top("Elevation", Samples::elevations()),
            self.row_top("Color schemes", samples.color_schemes()),
            self.row_top("System colors", Samples::system_colors(width)),
        ]
        .spacing(16.0)
        .alignment(Alignment::Leading)
    }

    fn icons(&self) -> impl View + Clone + use<> {
        hstack! {
            IconView::new(Icon::Folder)
                .size(IconSize::Large)
                .weight(IconWeight::Thin),
            IconView::new(Icon::Folder)
                .size(IconSize::Large)
                .weight(IconWeight::Normal),
            IconView::new(Icon::Folder)
                .size(IconSize::Large)
                .weight(IconWeight::Bold),
            IconView::new(Icon::Folder)
                .size(IconSize::Large)
                .filled(),
            IconView::new(Icon::Settings)
                .size(IconSize::Large)
                .filled()
                .color(Color::rgb(52u8, 120u8, 246u8)),
            IconView::new(Icon::Heart)
                .size(IconSize::Large)
                .filled()
                .color(Color::rgb(220u8, 55u8, 85u8)),
        }
        .spacing(14.0)
    }

    fn surface_styles(&self) -> impl View + Clone + use<> {
        let width = self.demo_width(320.0);
        let material = GlassMaterial::regular().opacity(0.55).blur_radius(12.0);
        let card = |label| {
            Text::new(label)
                .text_style(TextStyle::Callout)
                .padding(12.0)
                .frame((width - 24.0).max(0.0), 44.0)
        };
        ZStack::new((
            MaterialBackdrop { phase: 0 }.frame(width, 180.0),
            vstack![
                card("Bubble Glass")
                    .surface_style(SurfaceStyle::bubble_glass().material(material))
                    .corner_radius(12.0),
                card("Glass only").glass(material).corner_radius(12.0),
                card("Shadow only")
                    .surface_shadow(ElevationRole::Raised)
                    .fill(SystemColor::Surface)
                    .corner_radius(12.0),
            ]
            .spacing(12.0)
            .padding(12.0),
        ))
    }

    fn rich_text() -> impl View + Clone + use<> {
        vstack![
            RichText::markdown(
                "Mix **bold**, *italic*, ***both***, ~~struck~~ and `code` in one \
                 paragraph. It wraps between any two pieces, and 日本語の**太字**も使えます。",
            ),
            RichText::new("Any ")
                .span(TextSpan::new("size").font_size(26.0).weight(FontWeight::Semibold))
                .text(", ")
                .span(TextSpan::new("color").color(AdaptiveColor::new(
                    Color::rgb(200, 40, 90),
                    Color::rgb(255, 120, 160),
                )))
                .text(" or ")
                .span(TextSpan::new("highlight").background(Color::rgba(255, 200, 0, 110)))
                .text(" on one baseline."),
            RichText::markdown(
                "Links such as [the project page](https://github.com/petitstrawberry/scarlet-ui) \
                 open in the browser. Reach them with Tab, follow them with Enter. All of this can be selected and copied.",
            )
            .text_style(TextStyle::Callout)
            .tone(TextTone::Secondary),
        ]
        .spacing(10.0)
        .alignment(Alignment::Leading)
        .text_selection(true)
    }

    fn pictures() -> impl View + Clone + use<> {
        hstack![
            LANDSCAPE.clone().frame(96.0, 64.0),
            LANDSCAPE
                .clone()
                .fit_mode(ImageFit::Cover)
                .frame(48.0, 48.0)
                .clip_radius(24.0),
            BOAT.clone().frame(36.0, 36.0),
            BOAT.clone()
                .tint(ColorPalette::default().accent())
                .frame(36.0, 36.0),
            BALL.clone().frame(36.0, 36.0),
        ]
        .spacing(8.0)
        .alignment(Alignment::Center)
    }

    fn aspect_ratio() -> impl View + Clone + use<> {
        let tile = |mode| {
            LANDSCAPE
                .clone()
                .aspect_ratio(None, mode)
                .frame(72.0, 72.0)
                .background(SystemColor::SurfaceVariant)
                .clip_radius(8.0)
        };
        let screen = Text::new("16 : 9")
            .text_style(TextStyle::Callout)
            .frame(f32::INFINITY, f32::INFINITY)
            .background(SystemColor::Blue.with_opacity(0.25))
            .clip_radius(8.0)
            .aspect_ratio(16.0 / 9.0, ContentMode::Fit)
            .frame_height(72.0);
        hstack![tile(ContentMode::Fit), tile(ContentMode::Fill), screen]
            .spacing(8.0)
            .alignment(Alignment::Center)
    }

    fn display_page(&self) -> impl View + Clone + use<> {
        let content = vstack! {
            self.row_top(
                "Text",
                vstack![
                    Text::new("Text hierarchy").text_style(TextStyle::Headline),
                    Text::new("Readable content, clear emphasis").text_style(TextStyle::Body),
                    Text::new("Supporting detail shares the same type family.")
                        .text_style(TextStyle::Callout)
                        .tone(TextTone::Secondary),
                ]
                .spacing(8.0)
                .alignment(Alignment::Leading),
            ),
            self.row_top("RichText", Self::rich_text()),
            self.row_top("MarkdownView", MarkdownView::new(NOTES).frame_width(self.demo_width(420.0))),
            vstack![
                self.row("Images", Self::pictures()),
                self.row("Aspect ratio", Self::aspect_ratio()),
                self.row("Rectangle", self.rectangle()),
                self.row("Drawing", self.drawings()),
                self.row(
                    "Anchors",
                    SizePicker {
                        chosen: self.text_size.clone(),
                    },
                ),
                self.row_top("SgfxCanvas", self.sgfx_cube()),
            ]
            .spacing(16.0)
            .alignment(Alignment::Leading),
            self.row("Divider", self.divider()),
            self.row_top("Tabler Icons", self.icons()),
            self.row_top("Surface styles", self.surface_styles()),
            self.row_top("ScrollView both", self.scroll_view()),
            self.row_top("ScrollView x", self.horizontal_scroll_view()),
            self.row_top("ScrollView y", self.vertical_scroll_view()),
            self.configurable_layouts(),
            self.more_display(),
        }
        .spacing(16.0)
        .alignment(Alignment::Leading)
        .padding(self.page_padding());
        self.scroll_page(content)
    }
}

/// A part of a whole, which is drawn again while its state changes.
fn ring(part: &State<f32>) -> impl View + Clone + use<> {
    let shown = part.clone();
    Drawing::new(move |ctx, size| {
        let palette = ColorPalette::current();
        let center = Point::new(size.width / 2.0, size.height / 2.0);
        let radius = size.width.min(size.height) / 2.0 - 4.0;
        // Open at the bottom. Angles run clockwise from the right.
        let (start, sweep) = (135.0_f32.to_radians(), 270.0_f32.to_radians());
        ctx.stroke_arc(center, radius, start, sweep, 8.0, palette.border());
        let sweep = sweep * shown.get();
        ctx.stroke_arc(center, radius, start, sweep, 8.0, palette.primary());
    })
    .redraw_on(part)
    .frame(64.0, 64.0)
    .accessibility_label("Ring")
}

/// Values from 0 to 1 as a line, which is drawn again only for other values.
fn chart<const N: usize>(values: [f32; N]) -> impl View + Clone + use<N> {
    Drawing::of(values, |ctx, size, values| {
        let palette = ColorPalette::current();
        for quarter in 0..=4 {
            let y = size.height * quarter as f32 / 4.0;
            let end = Point::new(size.width, y);
            ctx.draw_line(Point::new(0.0, y), end, 1.0, palette.divider());
        }
        let step = size.width / (N.max(2) - 1) as f32;
        let place = |(index, value): (usize, &f32)| {
            Point::new(step * index as f32, size.height * (1.0 - value))
        };
        let line: Vec<_> = values.iter().enumerate().map(place).collect();
        ctx.stroke_line(line, 2.0, palette.primary());
    })
    .frame(140.0, 64.0)
    .accessibility_label("Chart")
}

const NOTES: &str = "\
### Release notes

- **Faster** scrolling, also in *long* lists
- [x] A `Calendar` and a date picker

> [!TIP]
> Select a row and press the arrow keys.

| Control | Since |
|:--|--:|
| `Table` | 1.0 |
| `MarkdownView` | 1.1 |

```rust
let view = MarkdownView::new(\"# Hello\"); // Any length
```
";

impl View for WidgetFactory {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(scarlet_ui::ComponentElement::new(self.clone()))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![
            &self.viewport,
            &self.page_width,
            &self.slider_value,
            &self.toggle_on,
            &self.toggle_off,
            &self.text_value,
            &self.study_count,
            &self.glass_quality,
            &self.glass_lens,
            &self.study_disabled_text,
            &self.study_disabled_selected,
            &self.selected,
            &self.system.scheme,
            &self.split_layout,
            &self.tab_bar_placement,
            &self.text_document,
            &self.text_selection,
        ]
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

impl Application for WidgetFactory {
    fn on_window_created(
        &mut self,
        context: &scarlet_ui::WindowContext,
        window: &mut dyn scarlet_ui::platform::PlatformWindow,
    ) {
        self.samples.set_window(context.window_id);
        let size = window.size();
        let safe = window.safe_area_insets();
        self.viewport.set(Size::new(
            (size.width - safe.left - safe.right).max(0.0),
            (size.height - safe.top - safe.bottom).max(0.0),
        ));
    }

    fn scenes(&self) -> impl Scene {
        let viewport = self.viewport.clone();

        WindowGroup::new(
            "main",
            self.system
                .window(Window::new(
                    "Widget Factory",
                    self.navigation().on_geometry_change(
                        |geometry| {
                            let size = geometry.size();
                            let safe = geometry.safe_area_insets();
                            Size::new(
                                (size.width - safe.left - safe.right).max(0.0),
                                (size.height - safe.top - safe.bottom).max(0.0),
                            )
                        },
                        move |size| viewport.set(size),
                    ),
                ))
                .app_id("org.scarlet-os.widget-factory")
                .remember_frame("main")
                .size(Size::new(860.0, 560.0))
                .content_safe_area(scarlet_ui::SafeAreaEdges::NONE)
                .menu_bar(self.menu_model()),
        )
    }

    // Each frame of the cube follows the one before it.
    fn on_frame_presented(&mut self, _: &scarlet_ui::WindowContext) {
        self.advance_cube();
    }

    fn on_render_error(
        &mut self,
        _: &scarlet_ui::WindowContext,
        failure: &scarlet_ui::RenderFailure,
    ) {
        match failure.kind {
            scarlet_ui::RenderFailureKind::Busy => return,
            // The runner drops this frame, so no other would follow it.
            scarlet_ui::RenderFailureKind::Rejected => self.advance_cube(),
            _ => {}
        }
        eprintln!("[widget-factory] {failure}");
    }
}

impl WidgetFactory {
    fn advance_cube(&mut self) {
        self.cube_revision = self.cube_revision.wrapping_add(1);
        let angle = self.cube_started_at.elapsed().as_secs_f32();
        self.cube_frame.set(cube_frame(
            self.cube_revision,
            angle,
            Arc::clone(&self.cube_mesh),
        ));
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn run_native() -> scarlet_ui::Result<()> {
    let mut app = WidgetFactory::new();
    app.run()
}

fn cube_frame(revision: u64, angle: f32, mesh: Arc<SgfxMesh>) -> Arc<SgfxCanvasFrame> {
    let aspect = 320.0 / 220.0;
    let projection = perspective_matrix(core::f32::consts::FRAC_PI_4, aspect, 0.1, 20.0);
    let model = mat4_mul(
        translation_matrix(0.0, 0.0, -5.0),
        mat4_mul(
            rotation_y_matrix(angle * 0.9 + 0.72),
            rotation_x_matrix(angle * 0.55 - 0.48),
        ),
    );
    let transform = mat4_mul(projection, model);
    Arc::new(
        SgfxCanvasFrame::new(revision, Color::rgb(10u8, 16u8, 30u8))
            .depth_tested()
            .reference_aspect(aspect)
            .draw(SgfxCanvasDraw::new(mesh, transform)),
    )
}

fn cube_mesh() -> Arc<SgfxMesh> {
    let mut vertices = Vec::with_capacity(36);
    push_cube_face(
        &mut vertices,
        [
            [-1.0, -1.0, 1.0],
            [1.0, -1.0, 1.0],
            [1.0, 1.0, 1.0],
            [-1.0, 1.0, 1.0],
        ],
        [0.98, 0.28, 0.34, 1.0],
    );
    push_cube_face(
        &mut vertices,
        [
            [-1.0, -1.0, -1.0],
            [-1.0, 1.0, -1.0],
            [1.0, 1.0, -1.0],
            [1.0, -1.0, -1.0],
        ],
        [0.28, 0.52, 0.98, 1.0],
    );
    push_cube_face(
        &mut vertices,
        [
            [1.0, -1.0, -1.0],
            [1.0, 1.0, -1.0],
            [1.0, 1.0, 1.0],
            [1.0, -1.0, 1.0],
        ],
        [0.32, 0.86, 0.62, 1.0],
    );
    push_cube_face(
        &mut vertices,
        [
            [-1.0, -1.0, -1.0],
            [-1.0, -1.0, 1.0],
            [-1.0, 1.0, 1.0],
            [-1.0, 1.0, -1.0],
        ],
        [0.98, 0.70, 0.25, 1.0],
    );
    push_cube_face(
        &mut vertices,
        [
            [-1.0, 1.0, -1.0],
            [-1.0, 1.0, 1.0],
            [1.0, 1.0, 1.0],
            [1.0, 1.0, -1.0],
        ],
        [0.72, 0.38, 0.96, 1.0],
    );
    push_cube_face(
        &mut vertices,
        [
            [-1.0, -1.0, -1.0],
            [1.0, -1.0, -1.0],
            [1.0, -1.0, 1.0],
            [-1.0, -1.0, 1.0],
        ],
        [0.24, 0.78, 0.92, 1.0],
    );
    SgfxMesh::new(vertices)
}

fn push_cube_face(vertices: &mut Vec<SgfxCanvasVertex>, corners: [[f32; 3]; 4], color: [f32; 4]) {
    for index in [0usize, 1, 2, 0, 2, 3] {
        let [x, y, z] = corners[index];
        vertices.push(SgfxCanvasVertex::new([x, y, z, 1.0], color));
    }
}

fn mat4_mul(lhs: [f32; 16], rhs: [f32; 16]) -> [f32; 16] {
    let mut result = [0.0; 16];
    for column in 0..4 {
        for row in 0..4 {
            let mut value = 0.0;
            for inner in 0..4 {
                value += lhs[inner * 4 + row] * rhs[column * 4 + inner];
            }
            result[column * 4 + row] = value;
        }
    }
    result
}

fn translation_matrix(x: f32, y: f32, z: f32) -> [f32; 16] {
    [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, y, z, 1.0,
    ]
}

fn rotation_x_matrix(angle: f32) -> [f32; 16] {
    let (sin, cos) = angle.sin_cos();
    [
        1.0, 0.0, 0.0, 0.0, 0.0, cos, sin, 0.0, 0.0, -sin, cos, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
}

fn rotation_y_matrix(angle: f32) -> [f32; 16] {
    let (sin, cos) = angle.sin_cos();
    [
        cos, 0.0, -sin, 0.0, 0.0, 1.0, 0.0, 0.0, sin, 0.0, cos, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
}

fn perspective_matrix(fov_y: f32, aspect: f32, near: f32, far: f32) -> [f32; 16] {
    let focal = 1.0 / (fov_y * 0.5).tan();
    [
        focal / aspect,
        0.0,
        0.0,
        0.0,
        0.0,
        focal,
        0.0,
        0.0,
        0.0,
        0.0,
        far / (near - far),
        -1.0,
        0.0,
        0.0,
        (near * far) / (near - far),
        0.0,
    ]
}

#[cfg(test)]
mod tests {
    // navigation! retains selection by call site; tests using the application's
    // navigation share that state even when their WidgetFactory values differ.
    static NAVIGATION_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    use super::*;
    use scarlet_ui::event::Phase;
    use scarlet_ui::views::SplitViewRenderObject;

    /// Whether this arranges a page, and not only has one inside.
    fn is_page(element: &dyn Element) -> bool {
        let layout = core::any::type_name::<FactoryPageLayout>();
        (element.type_name_debug()).ends_with(&format!("LayoutRenderObject<{layout}>>"))
    }

    #[test]
    fn text_decorations_follow_edits_and_utf8_byte_ranges() {
        let text = "前置き\n# 見出し\r\nTODO: fix\n# Another\nTODO";
        let (headings, diagnostics) = text_decorations(text);
        assert_eq!(
            headings
                .iter()
                .map(|s| &text[s.range.clone()])
                .collect::<Vec<_>>(),
            ["# 見出し", "# Another"]
        );
        assert_eq!(
            diagnostics
                .iter()
                .map(|s| &text[s.range.clone()])
                .collect::<Vec<_>>(),
            ["TODO", "TODO"]
        );
        let edited = text
            .replace("# 見出し", "Plain title")
            .replace("TODO", "Done");
        let (headings, diagnostics) = text_decorations(&edited);
        assert_eq!(headings.len(), 1);
        assert_eq!(&edited[headings[0].range.clone()], "# Another");
        assert!(diagnostics.is_empty());
        assert_eq!(text_decorations(""), (Vec::new(), Vec::new()));
    }

    #[test]
    fn slider_rows_center_tracks_and_keep_the_label_column_leading() {
        fn find<T: 'static>(element: &dyn Element, origin: Point) -> Option<Rect> {
            let origin = Point::new(
                origin.x + element.position().x,
                origin.y + element.position().y,
            );
            if element
                .render_object()
                .is_some_and(|r| r.as_any().is::<T>())
            {
                return Some(Rect::new(origin, element.bounds().size));
            }
            element
                .children()
                .iter()
                .find_map(|child| find::<T>(child.as_ref(), origin))
        }
        let app = WidgetFactory::new();
        for width in [600.0, 800.0] {
            app.page_width.set(width);
            let rows: Vec<Box<dyn View>> = vec![
                Box::new(app.row("Slider", app.slider())),
                Box::new(
                    app.row(
                        "Disabled",
                        Slider::new(app.slider_value.clone())
                            .enabled(false)
                            .frame(app.demo_width(280.0), 26.0),
                    ),
                ),
            ];
            for row in rows {
                let mut root = row.create_element();
                root.layout(LayoutConstraints::loose(width, 100.0));
                let label = find::<scarlet_ui::views::TextRenderObject>(root.as_ref(), Point::ZERO)
                    .unwrap();
                let slider =
                    find::<scarlet_ui::views::SliderRenderObject>(root.as_ref(), Point::ZERO)
                        .unwrap();
                assert_eq!(label.origin.x, 0.0);
                assert_eq!(
                    label.origin.y + label.size.height / 2.0,
                    slider.origin.y + slider.size.height / 2.0
                );
                assert!(slider.right() <= app.row_width());
            }
        }
    }

    #[test]
    fn disabled_toggle_and_slider_do_not_modify_live_values() {
        let app = WidgetFactory::new();
        let controls: Vec<Box<dyn View>> = vec![
            Box::new(Toggle::new(app.study_disabled_toggle.clone()).enabled(false)),
            Box::new(Slider::new(app.slider_value.clone()).enabled(false)),
        ];
        for control in controls {
            let mut element = control.create_element();
            element.layout(LayoutConstraints::tight(200., 32.));
            for event in [
                MouseEvent::ButtonPressed {
                    button: MouseButton::Left,
                    x: 180.0,
                    y: 16.0,
                    click_count: 1,
                },
                MouseEvent::ButtonReleased {
                    button: MouseButton::Left,
                    x: 180.0,
                    y: 16.0,
                    click_count: 1,
                },
            ] {
                element.handle_event(&Event::Mouse(event), Phase::Target);
            }
        }
        assert!(!app.study_disabled_toggle.get());
        assert_eq!(app.slider_value.get(), 0.42);
    }

    #[test]
    fn retained_factory_page_reflows_after_negotiating_mobile_safe_area() {
        let _navigation = NAVIGATION_TEST_LOCK.lock().unwrap();
        use scarlet_ui::platform::{
            PlatformBackend, PlatformWindow, PlatformWindowDefaults, WindowCreateRequest,
        };
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;
        type Result<T> = scarlet_ui::Result<T>;
        struct Probe {
            frames: Cell<usize>,
            last: RefCell<Option<scarlet_ui::Buffer>>,
        }
        struct Backend(Rc<Probe>);
        struct WindowMock {
            size: Size,
            probe: Rc<Probe>,
        }
        impl PlatformBackend for Backend {
            fn window_defaults(&mut self) -> PlatformWindowDefaults {
                PlatformWindowDefaults::new(false)
                    .with_decoration(scarlet_ui::WindowDecoration::NONE)
            }
            fn output_scale_milli(&mut self) -> u32 {
                1000
            }
            fn create_window(&mut self, _: WindowCreateRequest) -> Result<Box<dyn PlatformWindow>> {
                Ok(Box::new(WindowMock {
                    size: Size::new(390., 640.),
                    probe: self.0.clone(),
                }))
            }
        }
        struct RetainedBackend(scarlet_ui::renderer::CpuPaintBackend);
        impl scarlet_ui::renderer::PaintBackend for RetainedBackend {
            fn supports_retained_display_lists(&self) -> bool {
                true
            }
            fn resize(&mut self, size: Size, scale: u32) {
                self.0.resize(size, scale);
            }
            fn render<'a>(
                &'a mut self,
                context: &scarlet_ui::renderer::PaintContext<'_>,
                color: Color,
                logical: Option<&[Rect]>,
                physical: Option<&[scarlet_ui::compositor::DamageRect]>,
            ) -> Result<scarlet_ui::renderer::BackendFrame<'a>> {
                self.0.render(context, color, logical, physical)
            }
        }
        impl PlatformWindow for WindowMock {
            fn take_paint_backend(
                &mut self,
            ) -> Result<Option<Box<dyn scarlet_ui::renderer::PaintBackend>>> {
                Ok(Some(Box::new(RetainedBackend(
                    scarlet_ui::renderer::CpuPaintBackend::new(self.size, 1000, Color::WHITE),
                ))))
            }

            fn new(_: &str, _: &str, size: Size) -> Result<Self> {
                Ok(Self {
                    size,
                    probe: Rc::new(Probe {
                        frames: Cell::new(0),
                        last: RefCell::new(None),
                    }),
                })
            }
            fn poll_event(&mut self) -> Option<scarlet_ui::Event> {
                None
            }
            fn present(&mut self, buffer: &scarlet_ui::Buffer) {
                self.probe.frames.set(self.probe.frames.get() + 1);
                *self.probe.last.borrow_mut() = Some(buffer.clone());
            }
            fn set_title(&mut self, _: &str) {}
            fn size(&self) -> Size {
                self.size
            }
            fn safe_area_insets(&self) -> EdgeInsets {
                EdgeInsets::new(13., 41., 17., 29.)
            }
            fn resize(&mut self, width: u32, height: u32) -> Result<()> {
                self.size = Size::new(width as f32, height as f32);
                Ok(())
            }
            fn close(&mut self) -> Result<()> {
                Ok(())
            }
            fn minimize(&mut self) -> Result<()> {
                Ok(())
            }
            fn maximize(&mut self) -> Result<()> {
                Ok(())
            }
            fn set_fullscreen(&mut self, _: bool) -> Result<()> {
                Ok(())
            }
            fn restore(&mut self) -> Result<()> {
                Ok(())
            }
            fn request_move(&mut self) -> Result<()> {
                Ok(())
            }
            fn create_popup(&mut self, _: Point, _: Size) -> Result<u32> {
                Ok(0)
            }
            fn destroy_popup(&mut self, _: u32) -> Result<()> {
                Ok(())
            }
            fn set_workarea(&mut self, _: i32, _: i32, _: u32, _: u32) -> Result<()> {
                Ok(())
            }
            fn create_window_with_type(
                &mut self,
                app_id: &str,
                title: &str,
                size: Size,
                _: u32,
            ) -> Result<Self> {
                Self::new(app_id, title, size)
            }
            fn move_window(&mut self, _: i32, _: i32) -> Result<()> {
                Ok(())
            }
            fn set_window_type(&mut self, _: u32, _: u32) -> Result<()> {
                Ok(())
            }
            fn get_screen_size(&mut self) -> Result<(u32, u32)> {
                Ok((390, 640))
            }
            fn surface_id(&self) -> u32 {
                1
            }
            fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
                self
            }
            fn set_resizable(&mut self, _: bool) -> Result<()> {
                Ok(())
            }
            fn set_opaque(&mut self, _: bool) -> Result<()> {
                Ok(())
            }
            fn set_menu_titles(&mut self, _: &str) -> Result<()> {
                Ok(())
            }
        }
        let probe = Rc::new(Probe {
            frames: Cell::new(0),
            last: RefCell::new(None),
        });
        let app = WidgetFactory::new();
        app.navigation().selected_index_state().set(0);
        let mut tick = scarlet_ui::ApplicationRunner::new(Box::new(Backend(probe.clone())))
            .into_tick(app.clone())
            .unwrap();
        for _ in 0..8 {
            assert!(tick().unwrap().is_some());
        }
        assert_eq!(app.page_width.get(), 344.);
        assert!(app.stacked_rows());
        assert!(probe.frames.get() >= 2);
        let image = probe.last.borrow();
        let buffer = image.as_ref().unwrap();
        // The negotiated width is reported on the first frame, then the app
        // rebuilds its rows. Retained display lists must discard the wide initial
        // row subtree, not replay its ProgressView into the right safe area.
        let red = |pixel: u32| {
            let (r, g, b) = ((pixel >> 16) & 255, (pixel >> 8) & 255, pixel & 255);
            r > 150 && g < 100 && b < 130
        };
        assert!(
            buffer
                .as_slice()
                .iter()
                .filter(|&&pixel| red(pixel))
                .count()
                > 100,
            "the frame must contain rendered controls, not an empty target"
        );
        let unsafe_red = buffer
            .as_slice()
            .chunks(390)
            .take(500)
            .flat_map(|row| &row[373..])
            .filter(|&&pixel| red(pixel))
            .count();
        assert_eq!(
            unsafe_red, 0,
            "retained rows must reflow before painting inside the safe area"
        );
    }

    #[test]
    fn navigation_headers_fit_safe_areas_and_stay_fixed_while_pages_scroll() {
        let _navigation = NAVIGATION_TEST_LOCK.lock().unwrap();
        use scarlet_ui::views::{HeaderBarRenderObject, navigation::NavigationViewRenderObject};
        fn find<T: 'static>(element: &dyn Element) -> Option<&dyn Element> {
            if element
                .render_object()
                .is_some_and(|r| r.as_any().is::<T>())
            {
                return Some(element);
            }
            element
                .children()
                .iter()
                .find_map(|child| find::<T>(child.as_ref()))
        }
        fn bounds<T: 'static>(element: &dyn Element, parent: Point) -> Option<Rect> {
            let origin = Point::new(
                parent.x + element.position().x,
                parent.y + element.position().y,
            );
            if element
                .render_object()
                .is_some_and(|r| r.as_any().is::<T>())
            {
                return Some(Rect::new(origin, element.bounds().size));
            }
            // The chrome comes after the page, which has a header as a sample.
            element
                .children()
                .iter()
                .rev()
                .find_map(|child| bounds::<T>(child.as_ref(), origin))
        }
        fn page_bounds(element: &dyn Element, parent: Point) -> Option<Rect> {
            let place = element.position();
            let origin = Point::new(parent.x + place.x, parent.y + place.y);
            if is_page(element) {
                return Some(Rect::new(origin, element.bounds().size));
            }
            (element.children().iter()).find_map(|child| page_bounds(child.as_ref(), origin))
        }
        let app = WidgetFactory::new();
        for width in [375., 390., 549., 550., 562., 860., 1200.] {
            for safe in [EdgeInsets::ZERO, EdgeInsets::new(12., 32., 18., 34.)] {
                app.viewport.set(Size::new(
                    width - safe.left - safe.right,
                    640. - safe.top - safe.bottom,
                ));
                for selected in 0..4 {
                    let navigation = app.navigation();
                    navigation.selected_index_state().set(selected);
                    let mut root = navigation.create_element();
                    root.set_safe_area_insets(safe);
                    root.layout(LayoutConstraints::tight(width, 640.));
                    let header =
                        bounds::<HeaderBarRenderObject>(root.as_ref(), Point::ZERO).unwrap();
                    assert_eq!(header.top(), safe.top + 8.);
                    assert_eq!(header.size.height, 48.);
                    let sidebar = app.viewport.get().width
                        >= WidgetFactory::SIDEBAR_WIDTH + 24. + WidgetFactory::MIN_CONTENT_WIDTH;
                    let expected_left = safe.left
                        + if sidebar {
                            WidgetFactory::SIDEBAR_WIDTH + 16.
                        } else {
                            8.
                        };
                    assert_eq!(header.left(), expected_left);
                    assert_eq!(header.right(), width - safe.right - 8.);
                    let page = page_bounds(root.as_ref(), Point::ZERO).unwrap();
                    assert_eq!(
                        page.top(),
                        safe.top + 64.,
                        "reserve the measured header exactly once"
                    );
                    assert_eq!(page.size.width, header.size.width);
                    let nav = find::<NavigationViewRenderObject>(root.as_ref()).unwrap();
                    // Content, header, navigation: chrome stays on a separate plane.
                    assert_eq!(nav.children().len(), 3);
                    fn scroll(element: &mut dyn Element) -> bool {
                        if element.type_name_debug().starts_with(
                            "RenderElement<scarlet_ui_core::views::scroll::ScrollView<",
                        ) {
                            return element.handle_event(
                                &Event::Mouse(MouseEvent::Wheel {
                                    delta_x: 0.0,
                                    delta_y: -10_000.0,
                                    x: 4.0,
                                    y: 120.0,
                                    phase: scarlet_ui::event::WheelPhase::Started,
                                    source: scarlet_ui::event::ScrollSource::Trackpad,
                                }),
                                Phase::Target,
                            );
                        }
                        element
                            .children_mut()
                            .iter_mut()
                            .any(|c| scroll(c.as_mut()))
                    }
                    scroll(root.as_mut());
                    let after = page_bounds(root.as_ref(), Point::ZERO).unwrap();
                    assert!(after.top() <= page.top());
                    assert!(
                        after.bottom() <= 640. - safe.bottom + 0.5,
                        "last row remains reachable"
                    );
                    assert_eq!(
                        bounds::<HeaderBarRenderObject>(root.as_ref(), Point::ZERO),
                        Some(header)
                    );
                }
            }
        }
    }

    #[test]
    fn layout_gallery_keeps_glass_tabs_without_the_diagnostic_backdrop() {
        use scarlet_ui::renderer::{PaintCommand, PaintContext};
        fn inspect(element: &dyn Element, tabs: &mut usize, proofs: &mut usize) {
            if let Some(render) = element.render_object() {
                if render.as_any().is::<MaterialBackdropRender>() {
                    *proofs += 1;
                }
                if render
                    .as_any()
                    .is::<scarlet_ui::views::TabViewRenderObject>()
                {
                    *tabs += 1;
                    let mut ctx = PaintContext::new();
                    render.paint(&mut ctx, Point::ZERO);
                    assert_eq!(
                        ctx.commands()
                            .iter()
                            .filter(|command| matches!(
                                command,
                                PaintCommand::BackdropFilterRoundedRect { .. }
                            ))
                            .count(),
                        1,
                        "one glass bar with a flat selected face"
                    );
                }
            }
            for child in element.children() {
                inspect(child.as_ref(), tabs, proofs);
            }
        }
        let app = WidgetFactory::new();
        let mut root = app.configurable_layouts().create_element();
        root.layout(LayoutConstraints::tight(800.0, 600.0));
        let (mut tabs, mut proofs) = (0, 0);
        inspect(root.as_ref(), &mut tabs, &mut proofs);
        assert_eq!(tabs, 1);
        assert_eq!(
            proofs, 0,
            "diagnostic color card must not look like part of TabView"
        );

        let mut controls = app.controls_page().create_element();
        controls.layout(LayoutConstraints::tight(800.0, 600.0));
        inspect(controls.as_ref(), &mut tabs, &mut proofs);
        assert!(
            proofs > 0,
            "the explicit material stress study remains available"
        );
    }

    #[test]
    fn mixer_content_has_equal_columns_and_is_centered_inside_tab_view() {
        use scarlet_ui::renderer::{PaintCommand, PaintContext};
        fn labels(element: &dyn Element, origin: Point, out: &mut Vec<(String, Rect)>) {
            let origin = Point::new(
                origin.x + element.position().x,
                origin.y + element.position().y,
            );
            if let Some(render) = element.render_object()
                && render.as_any().is::<scarlet_ui::views::TextRenderObject>()
            {
                let mut paint = PaintContext::new();
                render.paint(&mut paint, origin);
                for command in paint.commands() {
                    if let PaintCommand::DrawText { text, .. } = command {
                        out.push((
                            text.clone(),
                            Rect::from_xywh(
                                origin.x,
                                origin.y,
                                render.size().width,
                                render.size().height,
                            ),
                        ));
                    }
                }
            }
            for child in element.children() {
                labels(child.as_ref(), origin, out);
            }
        }
        let app = WidgetFactory::new();
        for width in [375., 800., 1200.] {
            app.viewport.set(Size::new(width, 600.));
            for placement in [0, 1, 2] {
                app.tab_bar_placement.set(placement);
                let demo_width = app.demo_width(320.);
                let mut root = app.tab_view().create_element();
                root.layout(LayoutConstraints::tight(demo_width, 112.));
                let mut items = Vec::new();
                labels(root.as_ref(), Point::ZERO, &mut items);
                items.retain(|(label, _)| ["Ch 1", "Ch 2", "Master"].contains(&label.as_str()));
                assert_eq!(items.len(), 3);
                for (index, (label, rect)) in items.iter().enumerate() {
                    let center = rect.origin.x + rect.size.width * 0.5;
                    let expected = demo_width * 0.5 + (index as f32 - 1.) * 80.;
                    assert!(
                        (center - expected).abs() < 0.5,
                        "{label} at {center}, expected {expected} (width {width}, placement {placement})"
                    );
                    assert!((rect.origin.y - items[0].1.origin.y).abs() < 0.5);
                    assert!(rect.origin.y >= 0. && rect.origin.y + rect.size.height <= 112.);
                }
            }
        }
    }

    #[test]
    fn nested_scroll_demo_starts_with_readable_leading_heading_and_track_labels() {
        use scarlet_ui::renderer::{PaintCommand, PaintContext};
        fn labels(element: &dyn Element, origin: Point, out: &mut Vec<(String, Point)>) {
            let origin = Point::new(
                origin.x + element.position().x,
                origin.y + element.position().y,
            );
            if let Some(render) = element.render_object()
                && render.as_any().is::<scarlet_ui::views::TextRenderObject>()
            {
                let mut paint = PaintContext::new();
                render.paint(&mut paint, origin);
                for command in paint.commands() {
                    if let PaintCommand::DrawText { text, position, .. } = command {
                        out.push((text.clone(), *position));
                    }
                }
            }
            for child in element.children() {
                labels(child.as_ref(), origin, out);
            }
        }
        let app = WidgetFactory::new();
        for width in [375.0, 562.0, 1200.0] {
            app.viewport.set(Size::new(width, 600.0));
            let mut root = app.scroll_view().create_element();
            root.layout(LayoutConstraints::tight(app.demo_width(320.0), 160.0));
            let mut positions = Vec::new();
            labels(root.as_ref(), Point::ZERO, &mut positions);
            assert_eq!(positions.len(), 9);
            for (label, point) in positions {
                assert_eq!(
                    point.x, 12.0,
                    "{label} must start within the initial viewport"
                );
            }
        }
    }

    #[test]
    fn factory_pages_fit_responsive_widths_and_align_every_row_label() {
        use scarlet_ui::element::LayoutConstraints;
        use scarlet_ui::renderer::{PaintCommand, PaintContext};
        fn inspect(
            element: &dyn Element,
            origin: Point,
            root: bool,
            width: f32,
            labels: &mut Vec<(String, Rect)>,
            extent: &mut f32,
        ) {
            let origin = Point::new(
                origin.x + element.position().x,
                origin.y + element.position().y,
            );
            if let Some(render) = element.render_object() {
                let bounds = Rect::new(origin, render.size());
                assert!(
                    origin.x >= -0.5 && origin.x + bounds.size.width <= width + 0.5,
                    "{} exceeds page width{}: {:?}",
                    element.type_name_debug(),
                    width,
                    bounds
                );
                if is_page(element) {
                    *extent = bounds.size.height;
                }
                if *extent > 0.0 {
                    assert!(
                        origin.y + bounds.size.height <= *extent + 0.5,
                        "{} extends below the natural page height: {bounds:?} > {}",
                        element.type_name_debug(),
                        *extent
                    );
                }
                if render.as_any().is::<scarlet_ui::views::TextRenderObject>() {
                    let mut paint = PaintContext::new();
                    render.paint(&mut paint, origin);
                    for command in paint.commands() {
                        if let PaintCommand::DrawText { text, .. } = command {
                            labels.push((text.clone(), bounds));
                        }
                    }
                }
                // Deliberately oversized demo content is allowed only inside
                // a real clipping viewport (nested ScrollView/TextView/TabView).
                if *extent > 0.0 && !root && render.clip_bounds(origin).is_some() {
                    return;
                }
            }
            for child in element.children() {
                inspect(child.as_ref(), origin, false, width, labels, extent);
            }
        }
        let app = WidgetFactory::new();
        app.text_value.set("Retained across resize".into());
        app.slider_value.set(0.73);
        for width in [375.0, 390.0, 562.0, 860.0, 1200.0] {
            app.page_width.set(width);
            let pages: Vec<(&str, Box<dyn View>, &[&str])> = vec![
                (
                    "Overview",
                    Box::new(app.overview_page()),
                    &[
                        "ProgressView",
                        "Rectangle",
                        "Divider",
                        "ScrollView both",
                        "Split layout",
                        "SplitView",
                        "Tab bar",
                        "TabView",
                    ],
                ),
                (
                    "Controls",
                    Box::new(app.controls_page()),
                    &[
                        "Button",
                        "Spinner",
                        "Button styles",
                        "Toasts",
                        "Popover styles",
                        "Context menu",
                        "Hover",
                        "Toggle",
                        "Slider",
                        "ProgressView",
                        "Gauge",
                        "Badge",
                        "Custom button",
                        "Custom toggle",
                    ],
                ),
                (
                    "Inputs",
                    Box::new(app.inputs_page()),
                    &[
                        "TextField",
                        "Select",
                        "Slider",
                        "TextView",
                        "Settings",
                        "Choices",
                        "Decimals",
                        "Calendar",
                        "Grid",
                        "List with sections",
                        "TextView, code",
                        "Focus and keys",
                        "Keyboard shortcut",
                        "File dialog",
                    ],
                ),
                (
                    "Display",
                    Box::new(app.display_page()),
                    &[
                        "Text",
                        "Rectangle",
                        "SgfxCanvas",
                        "Divider",
                        "Tabler Icons",
                        "Surface styles",
                        "ScrollView both",
                        "ScrollView x",
                        "ScrollView y",
                        "Split layout",
                        "SplitView",
                        "Tab bar",
                        "TabView",
                        "TabView, simple",
                        "TabPane",
                        "ContentShell",
                        "LazyVStack",
                        "Scroll to a row",
                        "FlowStack",
                        "Own layout",
                        "GeometryReader",
                        "Divider, vertical",
                        "Text options",
                        "TextGrid",
                        "Image fit",
                        "Image loading",
                        "Clip",
                        "Scale and rotation",
                        "Transition",
                        "Animation",
                        "CanvasView",
                        "Elevation",
                        "Color schemes",
                        "System colors",
                    ],
                ),
            ];
            for (name, page, row_labels) in pages {
                let mut root = page.create_element();
                root.layout(LayoutConstraints::tight(app.content_width(), 180.0));
                let mut labels = Vec::new();
                let mut extent = 0.0;
                inspect(
                    root.as_ref(),
                    Point::ZERO,
                    true,
                    app.content_width(),
                    &mut labels,
                    &mut extent,
                );
                let mut previous_bottom = 0.0;
                for expected in row_labels {
                    let (_, bounds) = labels
                        .iter()
                        .find(|(label, _)| label == expected)
                        .unwrap_or_else(|| panic!("missing {expected} in {name}: {labels:?}"));
                    assert!(
                        (bounds.origin.x - app.page_padding()).abs() < 0.5,
                        "{name} {width}: {expected} label is not aligned: {bounds:?}"
                    );
                    assert!(bounds.origin.y >= previous_bottom);
                    previous_bottom = bounds.origin.y + bounds.size.height;
                }
                assert!(
                    extent >= previous_bottom + app.page_padding() - 0.5,
                    "{name}: natural content height must include final row and bottom padding"
                );
                println!(
                    "{name} window={width} page={} extent={extent} labels={labels:?}",
                    app.content_width()
                );
                // A collapsed/short viewport must not collapse natural content.
                root.layout(LayoutConstraints::tight(app.content_width(), 0.0));
                let mut after = 0.0;
                inspect(
                    root.as_ref(),
                    Point::ZERO,
                    true,
                    app.content_width(),
                    &mut Vec::new(),
                    &mut after,
                );
                assert!((after - extent).abs() < 0.5);
                root.layout(LayoutConstraints::tight(app.content_width(), 180.0));
                root.children_mut()[0].handle_event(
                    &Event::Mouse(MouseEvent::Wheel {
                        delta_x: 0.0,
                        delta_y: -10_000.0,
                        x: 4.0,
                        y: 80.0,
                        phase: scarlet_ui::event::WheelPhase::Started,
                        source: scarlet_ui::event::ScrollSource::Trackpad,
                    }),
                    Phase::Target,
                );
                let content_bottom = root.children()[0].children()[0].position().y + extent;
                assert!(
                    (content_bottom - 180.0).abs() < 0.5,
                    "{name} at {width}: final content must be reachable, bottom={content_bottom}"
                );
            }
        }
        assert_eq!(app.text_value.get(), "Retained across resize");
        assert_eq!(app.slider_value.get(), 0.73);
    }

    #[test]
    fn sketch_draws_with_stock_controls_and_retains_normalized_strokes() {
        use scarlet_ui::{ComponentElement, RenderingPipeline};
        fn bounds<T: 'static>(e: &dyn Element, parent: Point, out: &mut Vec<Rect>) {
            let p = Point::new(parent.x + e.position().x, parent.y + e.position().y);
            if let Some(r) = e.render_object() {
                if r.as_any().is::<T>() {
                    out.push(Rect::new(p, r.size()));
                }
            }
            for c in e.children() {
                bounds::<T>(c.as_ref(), p, out);
            }
        }
        fn rects<T: 'static>(p: &RenderingPipeline) -> Vec<Rect> {
            let mut out = Vec::new();
            bounds::<T>(p.element_tree().root().unwrap(), Point::ZERO, &mut out);
            out
        }
        fn event(p: &mut RenderingPipeline, event: MouseEvent) {
            p.handle_event(&Event::Mouse(event));
            p.render_with_damage();
        }
        fn click(p: &mut RenderingPipeline, r: Rect) {
            let x = r.origin.x + r.size.width / 2.;
            let y = r.origin.y + r.size.height / 2.;
            event(p, MouseEvent::Moved { x, y });
            event(
                p,
                MouseEvent::ButtonPressed {
                    button: MouseButton::Left,
                    x,
                    y,
                    click_count: 1,
                },
            );
            event(
                p,
                MouseEvent::ButtonReleased {
                    button: MouseButton::Left,
                    x,
                    y,
                    click_count: 1,
                },
            );
        }
        let app = Specimen::new();
        let mut p = RenderingPipeline::new();
        p.set_root(Box::new(ComponentElement::new_with_builder(
            app.clone(),
            |app| Box::new(app.body()),
        )));
        p.layout_initial();
        let initial = app.strokes.get();
        assert_eq!(initial.len(), 3);
        assert_eq!(app.frame.get().draw_count(), 1);
        for width in [320., 400., 460.] {
            app.resize_specimen(width);
            p.resize(Size::new(width, 300.));
            p.render_with_damage();
            let paper = rects::<scarlet_ui::SgfxCanvasRenderObject>(&p)[0];
            let buttons = rects::<scarlet_ui::views::ButtonRenderObject>(&p);
            let slider = rects::<scarlet_ui::views::SliderRenderObject>(&p)[0];
            eprintln!(
                "sketch width={width}: paper={paper:?}, buttons={buttons:?}, slider={slider:?}"
            );
            for r in buttons.into_iter().chain([paper, slider]) {
                assert!(
                    r.origin.x >= 0.
                        && r.origin.y >= 0.
                        && r.origin.x + r.size.width <= width + 0.1
                        && r.origin.y + r.size.height <= 300.1,
                    "{r:?}"
                );
            }
            assert_eq!(app.strokes.get(), initial);
        }
        let buttons = rects::<scarlet_ui::views::ButtonRenderObject>(&p);
        click(&mut p, buttons[4]);
        assert_eq!(app.color.get(), 2);
        let slider = rects::<scarlet_ui::views::SliderRenderObject>(&p)[0];
        let x = slider.origin.x + slider.size.width * 0.85;
        let y = slider.origin.y + slider.size.height / 2.;
        event(
            &mut p,
            MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x,
                y,
                click_count: 1,
            },
        );
        event(
            &mut p,
            MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x,
                y,
                click_count: 1,
            },
        );
        assert!(app.line_width.get() > 5.);
        let paper = rects::<scarlet_ui::SgfxCanvasRenderObject>(&p)[0];
        let x = paper.origin.x + 35.0;
        let y = paper.origin.y + 40.0;
        event(
            &mut p,
            MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x,
                y,
                click_count: 1,
            },
        );
        assert!(app.active.get());
        event(
            &mut p,
            MouseEvent::Moved {
                x: x + 35.0,
                y: y + 20.0,
            },
        );
        event(
            &mut p,
            MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: 500.0,
                y: y + 30.0,
                click_count: 1,
            },
        );
        assert!(!app.active.get());
        let drawn = app.strokes.get();
        assert_eq!(drawn.len(), 4);
        assert_eq!(drawn[3].color, Specimen::COLORS[2]);
        assert_eq!(drawn[3].width, app.line_width.get());
        assert!(drawn[3].points.len() >= 3);
        assert_eq!(drawn[3].points.last().unwrap().x, 1.);
        app.resize_specimen(320.);
        p.resize(Size::new(320., 300.));
        p.render_with_damage();
        assert_eq!(app.strokes.get(), drawn);
        let paper = rects::<scarlet_ui::SgfxCanvasRenderObject>(&p)[0];
        let x = paper.origin.x + 20.0;
        let y = paper.origin.y + 20.0;
        event(
            &mut p,
            MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x,
                y,
                click_count: 1,
            },
        );
        event(
            &mut p,
            MouseEvent::ButtonCancelled {
                button: MouseButton::Left,
                x,
                y,
            },
        );
        assert!(!app.active.get());
        let canceled = app.strokes.get();
        event(
            &mut p,
            MouseEvent::Moved {
                x: x + 70.0,
                y: y + 20.0,
            },
        );
        assert_eq!(app.strokes.get(), canceled);
        let undo = rects::<scarlet_ui::views::ButtonRenderObject>(&p)[0];
        click(&mut p, undo);
        assert_eq!(app.strokes.get(), drawn);
        let clear = rects::<scarlet_ui::views::ButtonRenderObject>(&p)[1];
        click(&mut p, clear);
        assert!(app.strokes.get().is_empty());
        assert_eq!(app.frame.get().draw_count(), 0);
        app.undo();
        assert!(app.strokes.get().is_empty());
    }

    #[test]
    fn sketch_direct_touch_routes_local_coordinates_and_cancels_multitouch() {
        use scarlet_ui::event::{TouchChange, TouchFrame, TouchPhase};
        use scarlet_ui::{ComponentElement, RenderingPipeline};
        let app = Specimen::new();
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(Box::new(ComponentElement::new_with_builder(
            app.clone(),
            |app| Box::new(app.body()),
        )));
        pipeline.layout_initial();
        pipeline.resize(Size::new(400.0, 300.0));
        pipeline.render_with_damage();
        fn paper_origin(element: &dyn Element, parent: Point) -> Option<Point> {
            let origin = Point::new(
                parent.x + element.position().x,
                parent.y + element.position().y,
            );
            if element
                .render_object()
                .is_some_and(|render| render.as_any().is::<scarlet_ui::SgfxCanvasRenderObject>())
            {
                return Some(origin);
            }
            element
                .children()
                .iter()
                .find_map(|child| paper_origin(child.as_ref(), origin))
        }
        let paper = paper_origin(pipeline.element_tree().root().unwrap(), Point::ZERO).unwrap();
        let start = (paper.x + 20.0, paper.y + 20.0);
        let mut serial = 0;
        let mut send = |id, phase, x, y| {
            serial += 1;
            pipeline.handle_event(&Event::TouchFrame(TouchFrame {
                seat_id: 0,
                serial,
                time_ns: serial * 16_000_000,
                changes: vec![TouchChange {
                    seat_id: 0,
                    serial,
                    time_ns: serial * 16_000_000,
                    id,
                    phase,
                    x,
                    y,
                    pressure: None,
                    touch_major: None,
                }],
            }));
            pipeline.render_with_damage();
        };
        send(1, TouchPhase::Down, start.0, start.1);
        assert_eq!(app.strokes.get().len(), 4);
        assert_eq!(
            app.strokes.get()[3].points[0],
            Point::new(20.0 / 376.0, 20.0 / 184.0)
        );
        send(1, TouchPhase::Move, 90.0, 100.0);
        assert!(
            app.active.get(),
            "awarded drag keeps drawing after press cancellation"
        );
        send(1, TouchPhase::Up, 450.0, 250.0);
        assert!(!app.active.get());
        assert_eq!(
            app.strokes.get()[3].points.last(),
            Some(&Point::new(1.0, 1.0))
        );
        let released = app.strokes.get();
        send(1, TouchPhase::Move, 100.0, 100.0);
        assert_eq!(app.strokes.get(), released);

        // A finger on a color has nothing to do with the stroke.
        send(2, TouchPhase::Down, start.0, start.1);
        send(3, TouchPhase::Down, 20.0, 250.0);
        let begun = app.strokes.get();
        send(2, TouchPhase::Move, 150.0, 120.0);
        assert!(app.active.get());
        assert_ne!(app.strokes.get(), begun);
        send(3, TouchPhase::Up, 20.0, 250.0);
        send(2, TouchPhase::Up, 150.0, 120.0);

        // A second finger on the paper must cancel even a pending stroke.
        send(2, TouchPhase::Down, start.0, start.1);
        send(3, TouchPhase::Down, start.0 + 60.0, start.1);
        assert!(!app.active.get());
        let interrupted = app.strokes.get();
        send(2, TouchPhase::Move, 150.0, 120.0);
        send(3, TouchPhase::Up, start.0 + 60.0, start.1);
        send(2, TouchPhase::Up, 150.0, 120.0);
        assert_eq!(app.strokes.get(), interrupted);
        send(4, TouchPhase::Down, 40.0, 80.0);
        send(4, TouchPhase::Move, 80.0, 110.0);
        send(4, TouchPhase::Cancel, 80.0, 110.0);
        let canceled = app.strokes.get();
        send(4, TouchPhase::Move, 120.0, 130.0);
        assert_eq!(app.strokes.get(), canceled);
        assert!(!app.active.get());
        assert_eq!(app.touch_id.get(), None);
    }

    #[test]
    fn sketch_total_point_budget_recovers_after_clear() {
        let app = Specimen::new();
        app.strokes.set(vec![SketchStroke {
            points: vec![Point::new(0.5, 0.5); 4096],
            color: Specimen::COLORS[0],
            width: 3.0,
        }]);
        app.begin_stroke(10.0, 10.0);
        assert!(!app.active.get());
        assert_eq!(app.strokes.get().len(), 1);
        app.active.set(true);
        app.extend_stroke(20.0, 20.0);
        assert_eq!(app.strokes.get()[0].points.len(), 4096);
        app.clear();
        app.begin_stroke(10.0, 10.0);
        assert!(app.active.get());
        assert_eq!(app.strokes.get()[0].points.len(), 1);
        assert_eq!(app.frame.get().draw_count(), 1);
    }

    #[test]
    fn factory_navigation_after_text_view_edit_needs_only_one_click() {
        let _navigation = NAVIGATION_TEST_LOCK.lock().unwrap();
        use scarlet_ui::event::{KeyCode, KeyEvent, KeyModifiers};
        use scarlet_ui::renderer::{PaintCommand, PaintContext};
        use scarlet_ui::{ComponentElement, RenderingPipeline, SceneBuilder};

        fn find_element(
            element: &dyn Element,
            predicate: &dyn Fn(&dyn Element) -> bool,
        ) -> Option<scarlet_ui::ElementId> {
            if predicate(element) {
                return Some(element.id());
            }
            element
                .children()
                .iter()
                .find_map(|child| find_element(child.as_ref(), predicate))
        }
        fn sidebar_label(pipeline: &RenderingPipeline, label: &str) -> (f32, f32) {
            let tree = pipeline.element_tree();
            let id = find_element(tree.root().unwrap(), &|element| {
                element.type_name_debug().contains("NavigationSidebar")
            })
            .expect("sidebar");
            let path = tree.find_path_ids(id).unwrap();
            let element = tree.find_element(id).unwrap();
            let origin = path.iter().fold(Point::ZERO, |origin, id| {
                let pos = tree.find_element(*id).unwrap().position();
                Point::new(origin.x + pos.x, origin.y + pos.y)
            });
            let mut paint = PaintContext::new();
            element.render_object().unwrap().paint(&mut paint, origin);
            paint
                .commands()
                .iter()
                .find_map(|command| match command {
                    PaintCommand::DrawText { text, position, .. } if text == label => {
                        Some((position.x + 4.0, position.y + 8.0))
                    }
                    _ => None,
                })
                .expect("sidebar label")
        }
        fn editor_id(pipeline: &RenderingPipeline) -> Option<scarlet_ui::ElementId> {
            find_element(pipeline.element_tree().root().unwrap(), &|element| {
                element.render_object().is_some_and(|render| {
                    render
                        .as_any()
                        .is::<scarlet_ui::views::TextViewRenderObject>()
                })
            })
        }
        fn click(pipeline: &mut RenderingPipeline, (x, y): (f32, f32)) {
            for event in [
                MouseEvent::Moved { x, y },
                MouseEvent::ButtonPressed {
                    button: MouseButton::Left,
                    x,
                    y,
                    click_count: 1,
                },
                MouseEvent::ButtonReleased {
                    button: MouseButton::Left,
                    x,
                    y,
                    click_count: 1,
                },
            ] {
                pipeline.handle_event(&Event::Mouse(event));
                pipeline.render_with_damage();
            }
        }
        let app = WidgetFactory::new();
        app.navigation().selected_index_state().set(0);
        let mut pipeline = RenderingPipeline::new();
        // Exactly the application's scene builder and listenables, rather than
        // a cached NavigationView. State edits reconstruct the complete Window.
        pipeline.set_root(Box::new(ComponentElement::new_with_builder(
            app.clone(),
            |app| {
                let mut builder = SceneBuilder::new();
                app.scenes().build(&mut builder);
                builder.into_declarations().remove(0).view
            },
        )));
        pipeline.layout_initial();
        pipeline.render_with_damage();
        // While the selection is on its way, labels are drawn inside its lens.
        let inputs = sidebar_label(&pipeline, "Inputs");
        let display = sidebar_label(&pipeline, "Display");
        click(&mut pipeline, inputs);
        let id = editor_id(&pipeline).expect("Inputs page contains TextView");
        let path = pipeline.element_tree().find_path_ids(id).unwrap();
        let origin = path.iter().fold(Point::ZERO, |origin, id| {
            let pos = pipeline
                .element_tree()
                .find_element(*id)
                .unwrap()
                .position();
            Point::new(origin.x + pos.x, origin.y + pos.y)
        });
        click(&mut pipeline, (origin.x + 40.0, origin.y + 45.0));
        for event in [
            KeyEvent::Pressed {
                keycode: KeyCode::End,
                modifiers: KeyModifiers::default(),
            },
            KeyEvent::Char { c: 'x' },
            KeyEvent::Pressed {
                keycode: KeyCode::Backspace,
                modifiers: KeyModifiers::default(),
            },
        ] {
            assert!(pipeline.handle_event(&Event::Keyboard(event)));
            pipeline.render_with_damage();
        }
        click(&mut pipeline, display);
        assert!(
            editor_id(&pipeline).is_none(),
            "first click must replace Inputs with Display"
        );
        let document = app.text_document.get().as_str().into_owned();
        click(&mut pipeline, inputs);
        assert!(
            editor_id(&pipeline).is_some(),
            "return navigation restores Inputs"
        );
        assert_eq!(app.text_document.get().as_str().into_owned(), document);
    }

    #[test]
    fn shared_menu_reflects_control_state_and_keeps_browser_shortcut_visible() {
        let app = WidgetFactory::new();
        let model = app.menu_model();
        assert_eq!(
            model
                .items()
                .iter()
                .map(MenuItemModel::title)
                .collect::<Vec<_>>(),
            ["Factory", "View", "Tools"]
        );
        let MenuEntry::Item(reset) = &model.items()[0].children_value()[0] else {
            panic!("reset entry");
        };
        assert!(!reset.enabled_value());
        let MenuEntry::Item(toggle) = &model.items()[1].children_value()[0] else {
            panic!("toggle entry");
        };
        assert!(toggle.checked_value());
        let MenuEntry::Item(text) = &model.items()[2].children_value()[1] else {
            panic!("text entry");
        };
        assert_eq!(text.shortcut_value(), Some("Ctrl+L"));
        app.toggle_on.set(false);
        let refreshed = app.menu_model();
        let MenuEntry::Item(reset) = &refreshed.items()[0].children_value()[0] else {
            panic!("reset entry");
        };
        assert!(reset.enabled_value());
        let MenuEntry::Item(toggle) = &refreshed.items()[1].children_value()[0] else {
            panic!("toggle entry");
        };
        assert!(!toggle.checked_value());
    }

    #[test]
    fn factory_defaults_keep_the_original_layout() {
        assert_eq!(
            split_layout_for_selection(0),
            (SplitAxis::Horizontal, SplitAxisPolicy::Fixed)
        );
        assert_eq!(tab_bar_placement_for_selection(0), TabBarPlacement::Top);
    }

    #[test]
    fn vertical_split_modes_leave_room_to_drag_the_divider() {
        for selection in [1, 2] {
            let (axis, axis_policy) = split_layout_for_selection(selection);
            let (min_first, min_second) = split_minimum_extents_for_selection(selection);
            let split = SplitView::new(Text::new("A"), Text::new("B"))
                .axis(axis)
                .axis_policy(axis_policy)
                .adaptive_stack_narrow_width(420.0)
                .fraction(0.34)
                .min_first(min_first)
                .min_second(min_second);
            let mut render_object = SplitViewRenderObject::from_view(&split);

            render_object.layout(LayoutConstraints::tight(320.0, 160.0));
            assert_eq!(render_object.effective_axis(), SplitAxis::Vertical);

            let initial_extent = render_object.first_extent();
            let divider_y = initial_extent.round();
            assert!(render_object.handle_event(
                &Event::Mouse(MouseEvent::ButtonPressed {
                    button: MouseButton::Left,
                    x: 20.0,
                    y: divider_y,
                    click_count: 1,
                }),
                Phase::Target,
            ));
            assert!(render_object.handle_event(
                &Event::Mouse(MouseEvent::Moved { x: 20.0, y: 100.0 }),
                Phase::Target,
            ));
            assert!(render_object.first_extent() > initial_extent + 20.0);
        }
    }
    #[test]
    fn factory_demo_buttons_keep_the_visible_default_glass_material() {
        use scarlet_ui::element::LayoutConstraints;
        use scarlet_ui::renderer::{PaintCommand, PaintContext};
        fn inspect(element: &dyn Element) -> usize {
            let mut count = 0;
            if let Some(render) = element.render_object()
                && render
                    .as_any()
                    .is::<scarlet_ui::views::ButtonRenderObject>()
            {
                let mut paint = PaintContext::new();
                render.paint(&mut paint, Point::ZERO);
                let tint = paint
                    .commands()
                    .iter()
                    .find_map(|command| match command {
                        PaintCommand::BackdropFilterRoundedRect { tint, .. } => Some(*tint),
                        _ => None,
                    })
                    .expect("demo button should retain its glass material");
                let expected = GlassMaterial::button().tint;
                assert_eq!(
                    (tint.r, tint.g, tint.b),
                    (expected.r, expected.g, expected.b)
                );
                // Disabled buttons retain the same tint with lower opacity.
                assert!(tint.a <= expected.a);
                count += 1;
            }
            count
                + element
                    .children()
                    .iter()
                    .map(|child| inspect(child.as_ref()))
                    .sum::<usize>()
        }
        let app = WidgetFactory::new();
        for (mut element, expected_count) in [
            (app.button().create_element(), 1),
            (app.control_study().create_element(), 2),
        ] {
            element.layout(LayoutConstraints::loose(1000.0, 2000.0));
            assert_eq!(inspect(element.as_ref()), expected_count);
        }
    }

    #[test]
    fn material_backdrop_padding_fits_narrow_pages() {
        let app = WidgetFactory::new();
        for width in [375.0, 590.0, 1180.0] {
            app.viewport.set(Size::new(width, 600.0));
            let backdrop = MaterialBackdropRender {
                phase: 0,
                size: Size::new(app.row_width(), 140.0),
            };
            assert!(backdrop.paint_outsets().left <= app.page_padding());
            assert!(backdrop.paint_outsets().right <= app.page_padding());
        }
    }

    /// Release-only observational benchmark of the real Controls scene. It
    /// renders offscreen with the same CPU pipeline, not a native screenshot.
    #[test]
    #[ignore = "manual release CPU material performance measurement"]
    fn measure_factory_glass_frame_budget() {
        use scarlet_ui::event::{Event, MouseButton, MouseEvent};
        use scarlet_ui::renderer::{PaintCommand, PaintContext};
        use scarlet_ui::{ComponentElement, RenderingPipeline, SceneBuilder};
        fn label_position(element: &dyn Element, parent: Point) -> Option<(f32, f32)> {
            let origin = Point::new(
                parent.x + element.position().x,
                parent.y + element.position().y,
            );
            if element.type_name_debug().contains("NavigationSidebar") {
                let mut ctx = PaintContext::new();
                element.render_object().unwrap().paint(&mut ctx, origin);
                return ctx.commands().iter().find_map(|command| match command {
                    PaintCommand::DrawText { text, position, .. } if text == "Controls" => {
                        Some((position.x + 4.0, position.y + 8.0))
                    }
                    _ => None,
                });
            }
            element
                .children()
                .iter()
                .find_map(|child| label_position(child.as_ref(), origin))
        }
        for scale in [1000, 2000] {
            let app = WidgetFactory::new();
            let size = Size::new(1180.0, 812.0);
            app.viewport.set(size);
            let mut pipeline = RenderingPipeline::new();
            pipeline.set_root(Box::new(ComponentElement::new_with_builder(
                app.clone(),
                |app| {
                    let mut builder = SceneBuilder::new();
                    app.scenes().build(&mut builder);
                    builder.into_declarations().remove(0).view
                },
            )));
            pipeline.set_scale_milli(scale);
            pipeline.resize(size);
            pipeline.layout_initial();
            let (x, y) = label_position(pipeline.element_tree().root().unwrap(), Point::ZERO)
                .expect("Controls navigation label");
            pipeline.render_with_damage();
            for event in [
                MouseEvent::Moved { x, y },
                MouseEvent::ButtonPressed {
                    button: MouseButton::Left,
                    x,
                    y,
                    click_count: 1,
                },
                MouseEvent::ButtonReleased {
                    button: MouseButton::Left,
                    x,
                    y,
                    click_count: 1,
                },
            ] {
                pipeline.handle_event(&Event::Mouse(event));
                pipeline.render_with_damage();
            }
            for index in 1..=3 {
                app.study_count.set(index);
                assert!(pipeline.render_with_damage().is_some());
            }
            let mut milliseconds = Vec::new();
            for index in 100..120 {
                app.study_count.set(index);
                let start = std::time::Instant::now();
                assert!(pipeline.render_with_damage().is_some());
                milliseconds.push(start.elapsed().as_secs_f64() * 1000.0);
            }
            milliseconds.sort_by(f64::total_cmp);
            assert!(
                pipeline.render_with_damage().is_none(),
                "idle glass must not keep repainting"
            );
            println!(
                "FACTORY_GLASS_CPU scale={} median_ms={:.3} p95_ms={:.3} logical=1180x812 samples=20",
                scale, milliseconds[10], milliseconds[19]
            );
        }
    }
    #[test]
    fn static_controls_retains_one_background_backed_scroll_recording() {
        use scarlet_ui::event::{Event, MouseEvent, ScrollSource, WheelPhase};
        use scarlet_ui::renderer::{BackendFrame, PaintBackend, PaintCommand, PaintContext};
        use scarlet_ui::{ComponentElement, RenderingPipeline};
        use std::{cell::RefCell, rc::Rc};
        struct Capture(Rc<RefCell<Vec<(u64, Rect)>>>);
        impl PaintBackend for Capture {
            fn supports_retained_display_lists(&self) -> bool {
                true
            }
            fn resize(&mut self, _: Size, _: u32) {}
            fn render<'a>(
                &'a mut self,
                ctx: &PaintContext<'_>,
                _: Color,
                _: Option<&[Rect]>,
                _: Option<&[scarlet_ui::compositor::DamageRect]>,
            ) -> scarlet_ui::Result<BackendFrame<'a>> {
                let mut lists = self.0.borrow_mut();
                lists.clear();
                for command in ctx.commands() {
                    if let PaintCommand::DrawDisplayList { list, .. } = command {
                        if list.reads_backdrop() {
                            if let Some(bounds) = list.raster_cache_bounds() {
                                lists.push((list.identity(), bounds));
                            }
                        }
                    }
                }
                Ok(BackendFrame::External)
            }
        }
        let app = WidgetFactory::new();
        let size = Size::new(500., 800.);
        app.viewport.set(size);
        let lists = Rc::new(RefCell::new(Vec::new()));
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(Box::new(ComponentElement::new_with_builder(
            app.clone(),
            |app| Box::new(app.controls_page().frame(500., 800.)),
        )));
        pipeline.set_paint_backend(Box::new(Capture(Rc::clone(&lists))));
        pipeline.set_scale_milli(2000);
        pipeline.resize(size);
        pipeline.layout_initial();
        pipeline.render_for_present().unwrap();
        let original = lists.borrow().clone();
        assert_eq!(
            original.len(),
            1,
            "the static page and its glass background must remain a single cacheable layer"
        );
        assert_eq!(original[0].1.size.width, size.width);
        assert!(
            original[0].1.size.height > size.height,
            "the layer covers the entire scroll content"
        );
        for delta in [-4.0, -4.0, -40.0] {
            pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
                x: 100.0,
                y: 100.0,
                delta_x: 0.0,
                delta_y: delta,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }));
            pipeline.render_for_present().unwrap();
            assert_eq!(
                *lists.borrow(),
                original,
                "scrolling must reuse the immutable page recording"
            );
        }
        app.study_count.set(1);
        pipeline.render_for_present().unwrap();
        assert_eq!(lists.borrow().len(), 1);
        assert_ne!(
            lists.borrow()[0].0,
            original[0].0,
            "a changed backdrop must replace the cached recording"
        );
    }
    #[test]
    fn showing_more_of_the_order_form_keeps_the_scroll_position() {
        let _navigation_guard = NAVIGATION_TEST_LOCK.lock().unwrap();
        use scarlet_ui::event::{Event, MouseEvent, ScrollSource, WheelPhase};
        use scarlet_ui::{ComponentElement, RenderingPipeline, SceneBuilder};
        // Where "More" is in the window.
        fn label(element: &dyn Element, origin: Point) -> Option<f32> {
            let position = element.position();
            let origin = Point::new(origin.x + position.x, origin.y + position.y);
            // The header of the group, which stays where it is.
            if element.type_name_debug().contains("disclosure") {
                return Some(origin.y);
            }
            (element.children().iter()).find_map(|child| label(child.as_ref(), origin))
        }
        let size = Size::new(860., 560.);
        for scrolled in [500.0, 580.0] {
            let app = WidgetFactory::new();
            app.viewport.set(size);
            app.navigation().selected_index_state().set(2);
            let mut pipeline = RenderingPipeline::new();
            pipeline.set_root(Box::new(ComponentElement::new_with_builder(
                app.clone(),
                |app| {
                    let mut builder = SceneBuilder::new();
                    app.scenes().build(&mut builder);
                    builder.into_declarations().remove(0).view
                },
            )));
            pipeline.resize(size);
            pipeline.layout_initial();
            pipeline.render_for_present().unwrap();
            pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
                x: size.width - 100.0,
                y: 300.0,
                delta_x: 0.0,
                delta_y: -scrolled,
                phase: WheelPhase::Moved,
                source: ScrollSource::Trackpad,
            }));
            pipeline.render_for_present().unwrap();
            let place = |pipeline: &RenderingPipeline| {
                label(pipeline.element_tree().root().unwrap(), Point::ZERO).unwrap()
            };
            let before = place(&pipeline);
            assert!((0.0..560.).contains(&before), "{before}");
            for more in [true, false] {
                scarlet_ui::animation::with_animation(
                    scarlet_ui::animation::Animation::ease_out(std::time::Duration::from_millis(
                        160,
                    )),
                    || app.order.update(|order| order.more = more),
                );
                for _ in 0..4 {
                    pipeline.render_for_present().unwrap();
                    assert_eq!(place(&pipeline), before, "{scrolled} {more}");
                    pipeline.advance_animations(std::time::Duration::from_millis(60));
                }
            }
        }
    }
    #[test]
    fn slider_notifications_preserve_unrelated_scroll_recordings_and_cache_lineage() {
        let _navigation_guard = NAVIGATION_TEST_LOCK.lock().unwrap();
        use scarlet_ui::renderer::{
            BackendFrame, DisplayList, PaintBackend, PaintCommand, PaintContext,
        };
        use scarlet_ui::{ComponentElement, RenderingPipeline};
        use std::{cell::RefCell, rc::Rc, sync::Arc};
        struct Capture(
            Rc<RefCell<Option<Arc<DisplayList>>>>,
            Rc<RefCell<Option<Vec<scarlet_ui::compositor::DamageRect>>>>,
        );
        impl PaintBackend for Capture {
            fn supports_retained_display_lists(&self) -> bool {
                true
            }
            fn resize(&mut self, _: Size, _: u32) {}
            fn render<'a>(
                &'a mut self,
                ctx: &PaintContext<'_>,
                _: Color,
                _: Option<&[Rect]>,
                damage: Option<&[scarlet_ui::compositor::DamageRect]>,
            ) -> scarlet_ui::Result<BackendFrame<'a>> {
                *self.1.borrow_mut() = damage.map(|d| d.to_vec());
                for command in ctx.commands() {
                    if let PaintCommand::DrawDisplayList { list, .. } = command {
                        if list
                            .raster_cache_bounds()
                            .is_some_and(|r| r.size.height > 800.)
                        {
                            *self.0.borrow_mut() = Some(list.clone());
                        }
                    }
                }
                Ok(BackendFrame::External)
            }
        }
        let app = WidgetFactory::new();
        app.viewport.set(Size::new(500., 800.));
        let capture = Rc::new(RefCell::new(None));
        let damage = Rc::new(RefCell::new(None));
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(Box::new(ComponentElement::new_with_builder(
            app.clone(),
            |app| {
                // Intentionally keep the broad subscription: recording reuse must
                // not depend on changing the application's State ownership model.
                let _ = app.slider_value.get();
                Box::new(app.controls_page().frame(500., 800.))
            },
        )));
        pipeline.set_paint_backend(Box::new(Capture(capture.clone(), damage.clone())));
        pipeline.resize(Size::new(500., 800.));
        pipeline.layout_initial();
        pipeline.render_for_present().unwrap();
        let original = capture.borrow().as_ref().unwrap().clone();
        let static_ids = original
            .context()
            .commands()
            .iter()
            .filter_map(|c| match c {
                PaintCommand::DrawDisplayList { origin, list } if origin.y < 500. => {
                    Some(list.identity())
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(
            static_ids.len() > 10,
            "the page preserves separate child recordings"
        );
        for value in [0.1, 0.3, 0.6, 0.9, 0.42] {
            app.slider_value.set(value);
            pipeline.render_for_present().unwrap();
            let owner = pipeline.pipeline_owner();
            assert!(owner.last_children_ids().is_empty());
            assert!(owner.last_composite_ids().is_empty());
            assert!(
                owner.last_paint_ids().iter().all(|id| pipeline
                    .element_tree()
                    .find_element(*id)
                    .unwrap()
                    .children()
                    .is_empty()),
                "slider changes must not mark a whole page for paint"
            );
            let next = capture.borrow().as_ref().unwrap().clone();
            assert_eq!(next.cache_identity(), original.cache_identity());
            let ids = next
                .context()
                .commands()
                .iter()
                .filter_map(|c| match c {
                    PaintCommand::DrawDisplayList { list, .. } => Some(list.identity()),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert!(
                static_ids.iter().all(|id| ids.contains(id)),
                "slider changes must not recreate unrelated records"
            );
            let damage = next
                .damage_since(&original, 1000)
                .expect("ordinary controls have bounded paint");
            assert!(
                damage.iter().all(|r| r.top() > 500.),
                "slider updates must not invalidate the static material study: {damage:?}"
            );
        }
        drop(pipeline);
        // Exercise the actual scene builder too, including navigation and the
        // dynamic Reset menu. The application's broad subscriptions stay live.
        fn editor_bounds(element: &dyn Element, origin: Point) -> Option<Rect> {
            let position = element.position();
            let origin = Point::new(origin.x + position.x, origin.y + position.y);
            if element
                .render_object()
                .is_some_and(|r| r.as_any().is::<scarlet_ui::views::TextViewRenderObject>())
            {
                return Some(Rect::new(origin, element.bounds().size));
            }
            element
                .children()
                .iter()
                .find_map(|child| editor_bounds(child.as_ref(), origin))
        }
        for page in [1, 2] {
            app.navigation().selected_index_state().set(page);
            let mut full = RenderingPipeline::new();
            full.set_root(Box::new(ComponentElement::new_with_builder(
                app.clone(),
                |app| {
                    let mut builder = scarlet_ui::SceneBuilder::new();
                    app.scenes().build(&mut builder);
                    builder.into_declarations().remove(0).view
                },
            )));
            full.set_paint_backend(Box::new(Capture(capture.clone(), damage.clone())));
            full.layout_initial();
            if page == 2 {
                full.set_scale_milli(2000);
                full.resize(Size::new(540., 680.));
                full.handle_event(&scarlet_ui::Event::TabletPresentationChanged { active: true });
            }
            for _ in 0..4 {
                full.render_for_present().unwrap();
            }
            for value in [0.1, 0.3, 0.6, 0.9, 0.42] {
                app.slider_value.set(value);
                full.render_for_present().unwrap();
                assert!(
                    full.pipeline_owner().last_paint_ids().iter().all(|id| full
                        .element_tree()
                        .find_element(*id)
                        .unwrap()
                        .children()
                        .is_empty()),
                    "real scenes must not dirty whole pages for slider updates"
                );
                if page == 2 {
                    let dirty = full.pipeline_owner().last_paint_ids();
                    assert!(
                        dirty.iter().all(|id| full
                            .element_tree()
                            .find_element(*id)
                            .unwrap()
                            .render_object()
                            .is_some_and(|r| r
                                .as_any()
                                .is::<scarlet_ui::views::SliderRenderObject>())),
                        "slider notifications must not repaint an unchanged editor or select"
                    );
                    let editor =
                        editor_bounds(full.element_tree().root().unwrap(), Point::ZERO).unwrap();
                    let factor = full.scale_milli().max(1) as f32 / 1000.;
                    let damage = damage.borrow();
                    let damage = damage.as_ref().expect("slider updates have partial damage");
                    assert!(
                        damage.iter().all(|&(x, y, w, h)| !Rect::from_xywh(
                            x as f32 / factor,
                            y as f32 / factor,
                            w as f32 / factor,
                            h as f32 / factor
                        )
                        .overlaps(&editor)),
                        "cached page reconstruction must not pull in the unchanged editor: {damage:?}"
                    );
                }
                let menu = app.menu_model();
                let MenuEntry::Item(reset) = &menu.items()[0].children_value()[0] else {
                    panic!("reset menu");
                };
                assert_eq!(reset.enabled_value(), value != 0.42);
            }
        }
    }

    #[test]
    fn a_level_knob_turns_in_whole_decibels_and_springs_back_to_none() {
        let app = WidgetFactory::new();
        let mut pipeline = scarlet_ui::pipeline::RenderingPipeline::new();
        let row = vstack![hstack![app.knobs(), Spacer::new()], Spacer::new()];
        let window = Window::new("Knobs", row).decorated(false).shadow(false);
        pipeline.set_root(window.size(Size::new(300.0, 100.0)).create_element());
        pipeline.layout_initial();
        let mut drag = |x: f32, count| {
            for event in [
                MouseEvent::ButtonPressed {
                    button: MouseButton::Left,
                    x,
                    y: 20.0,
                    click_count: count,
                },
                // A quarter of the way.
                MouseEvent::Moved { x, y: 50.0 },
                MouseEvent::ButtonReleased {
                    button: MouseButton::Left,
                    x,
                    y: 50.0,
                    click_count: count,
                },
            ] {
                pipeline.handle_event(&Event::Mouse(event));
            }
            app.level.get()
        };
        // 16.5 less, in whole steps.
        assert_eq!(drag(20.0, 1), -28.0);
        assert_eq!(drag(20.0, 2), 0.0);
        // The second one is disabled.
        assert_eq!(drag(134.0, 1), 0.0);
        let tree = pipeline.accessibility_tree();
        let texts: Vec<_> = (tree.nodes.iter())
            .filter(|node| node.properties.label == "Level")
            .map(|node| (&*node.properties.value, node.properties.disabled))
            .collect();
        assert_eq!(texts, [("0 dB", false), ("0 dB", true)]);
    }

    #[test]
    fn return_goes_on_and_sign_in_goes_to_the_empty_field() {
        use scarlet_ui::event::MouseButton;
        let form = WidgetFactory::new().sign_in;
        let mut pipeline = scarlet_ui::pipeline::RenderingPipeline::new();
        let row = vstack![hstack![form.form(240.0), Spacer::new()], Spacer::new()];
        let window = Window::new("Sign in", row).decorated(false).shadow(false);
        pipeline.set_root(window.size(Size::new(300.0, 300.0)).create_element());
        pipeline.layout_initial();
        let sign_in = |pipeline: &mut scarlet_ui::pipeline::RenderingPipeline| {
            let tree = pipeline.accessibility_tree();
            let button = tree.nodes.iter();
            let button = button.filter(|node| node.properties.label == "Sign In");
            let bounds = button.last().unwrap().bounds;
            let (x, y) = (bounds.left() + 5.0, bounds.top() + 5.0);
            for event in [
                MouseEvent::ButtonPressed {
                    button: MouseButton::Left,
                    x,
                    y,
                    click_count: 1,
                },
                MouseEvent::ButtonReleased {
                    button: MouseButton::Left,
                    x,
                    y,
                    click_count: 1,
                },
            ] {
                pipeline.handle_event(&Event::Mouse(event));
            }
            pipeline.render_with_damage();
            form.focus.get()
        };
        assert_eq!(sign_in(&mut pipeline), Some(SignInField::Name));
        for key in [
            KeyEvent::Char { c: 'a' },
            KeyEvent::Pressed {
                keycode: KeyCode::Enter,
                modifiers: Default::default(),
            },
        ] {
            pipeline.handle_event(&Event::Keyboard(key));
        }
        pipeline.render_with_damage();
        assert_eq!(form.focus.get(), Some(SignInField::Password));
        assert_eq!(sign_in(&mut pipeline), Some(SignInField::Password));
        pipeline.handle_event(&Event::Keyboard(KeyEvent::Char { c: 'b' }));
        assert_eq!((&*form.name.get(), &*form.password.get()), ("a", "b"));
        assert_eq!(sign_in(&mut pipeline), None);
        assert_eq!(form.toasts.get().len(), 1);
    }
}
