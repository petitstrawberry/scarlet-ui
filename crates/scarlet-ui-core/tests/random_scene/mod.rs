//! A window with many kinds of views that random changes are made to. Two of
//! them that get the same changes must look the same after each frame, even if
//! one paints only what changed and the other one everything.

use scarlet_ui_core::element::{ComponentElement, Element, UpdateResult};
use scarlet_ui_core::pipeline::RenderingPipeline;
use scarlet_ui_core::prelude::*;
use scarlet_ui_core::backend::PaintBackend;
use scarlet_ui_core::{RenderObject, RenderElement};
use std::any::Any;
use std::rc::Rc;
use std::time::Duration;

pub mod clips;

/// Where [`Part::Clip`] is, if it is not turned, and the radius of its corners.
#[allow(dead_code)]
pub const CLIP: (Rect, f32) = (Rect::from_xywh(6.0, 6.0, 130.0, 90.0), 24.0);

pub const SIZE: Size = Size {
    width: 220.0,
    height: 180.0,
};
const ROWS: u32 = 14;
const LAZY_ROWS: usize = 40;

pub struct Random(u32);

impl Random {
    pub fn new(seed: u32) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9).max(1))
    }

    pub fn below(&mut self, end: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 % end
    }
}

/// What there is besides a scrolled list of rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Nothing that shows what is behind it or is not drawn upright and opaque.
    /// Only then the CPU renderer keeps pictures of parts of the window.
    Plain,
    /// Glass above the rows.
    Panel,
    /// A popover next to a small view.
    Popover,
    /// A list of options that opens above everything.
    Select,
    /// Lazy rows with section headers that stay in sight instead of the rows.
    Sticky,
    Field,
    /// Round corners around the scrolled rows.
    Clip,
    /// The whole list is turned and scaled.
    Turned,
    /// The whole list fades.
    Faded,
    /// Lazy rows in a column without any width beside a select.
    Narrow,
    /// A row that scrolls sideways.
    Nested,
    /// The only glass of a plain window, which comes and goes with the popover.
    Glimpse,
}

const PARTS: [Part; 10] = [
    Part::Panel,
    Part::Popover,
    Part::Select,
    Part::Sticky,
    Part::Field,
    Part::Clip,
    Part::Turned,
    Part::Faded,
    Part::Narrow,
    Part::Nested,
];

#[derive(Clone, Copy, Debug)]
pub enum Change {
    Size(u32, f32, f32),
    Color(u32),
    /// Take a row away, or put it back at a place.
    Row(u32, u32, bool),
    Reverse(bool),
    Move(f32),
    Turn(f32, f32),
    Fade(f32),
    Scroll(f32, f32, f32, f32),
    Popover,
    Type(char),
    Click(f32, f32),
    Hover(f32, f32),
    Advance(u64),
}

/// A window and what happens to it, frame by frame.
#[derive(Clone, Debug)]
pub struct Script {
    pub parts: Vec<Part>,
    pub frames: Vec<Vec<Change>>,
}

impl Script {
    pub fn random(seed: u32, frames: usize, plain: bool) -> Self {
        let mut random = Random::new(seed);
        let mut parts: Vec<_> = (PARTS.into_iter())
            .filter(|_| random.below(4) == 0)
            .collect();
        if plain {
            parts.push(Part::Plain);
            if seed / 4 % 2 == 0 {
                parts.push(Part::Glimpse);
            }
        }
        let frames = (0..frames)
            .map(|_| {
                (0..=random.below(2))
                    .map(|_| Self::change(&mut random))
                    .collect()
            })
            .collect();
        Self { parts, frames }
    }

    fn change(random: &mut Random) -> Change {
        let animated = random.below(2) == 0;
        let x = random.below(SIZE.width as u32) as f32;
        let y = random.below(SIZE.height as u32) as f32;
        match random.below(16) {
            0 => Change::Size(
                random.below(ROWS),
                10.0 + random.below(80) as f32,
                6.0 + random.below(20) as f32,
            ),
            1 => Change::Color(random.below(ROWS)),
            2 | 3 => Change::Row(random.below(ROWS), random.below(ROWS), animated),
            4 => Change::Reverse(animated),
            5 => Change::Move(random.below(160) as f32 / 4.0),
            6 => Change::Turn(random.below(90) as f32, 0.5 + random.below(8) as f32 / 8.0),
            7 => Change::Fade(random.below(5) as f32 / 4.0),
            8 => Change::Scroll(x, y, 0.0, random.below(100) as f32 / 2.0 - 25.0),
            9 => Change::Scroll(x, y, random.below(50) as f32 - 25.0, 0.0),
            10 => Change::Popover,
            11 => Change::Type(char::from(b'a' + random.below(26) as u8)),
            // Often a select, the one that moves or the one that scrolls.
            12 => match random.below(3) {
                0 => Change::Click(150.0, 132.0),
                1 => Change::Click(70.0, 18.0),
                _ => Change::Click(x, y),
            },
            13 => Change::Hover(x, y),
            _ => Change::Advance(16 * (1 + u64::from(random.below(3)))),
        }
    }

    /// The shortest script found that still fails.
    pub fn reduce(mut self, fails: &dyn Fn(&Self) -> bool) -> Self {
        loop {
            let mut shorter = Vec::new();
            for index in 0..self.parts.len() {
                let mut script = self.clone();
                script.parts.remove(index);
                shorter.push(script);
            }
            let mut length = self.frames.len();
            while length > 0 {
                for start in (0..self.frames.len()).step_by(length) {
                    let mut script = self.clone();
                    script
                        .frames
                        .drain(start..(start + length).min(self.frames.len()));
                    shorter.push(script);
                }
                length /= 2;
            }
            for (index, frame) in self.frames.iter().enumerate() {
                for change in (0..frame.len()).filter(|_| frame.len() > 1) {
                    let mut script = self.clone();
                    script.frames[index].remove(change);
                    shorter.push(script);
                }
            }
            match shorter.into_iter().find(|script| fails(script)) {
                Some(script) => self = script,
                None => return self,
            }
        }
    }
}

fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(value)
}

fn color(id: u32) -> Color {
    let part = |by: u32| (id * by % 200) as u8;
    Color::rgb(part(97), part(61), part(151))
}

/// Shows a color and has a size from a state.
#[derive(Clone)]
struct Leaf {
    color: State<Color>,
    size: State<Size>,
    /// Whether it is as large as it wants to be in any space.
    rigid: bool,
}

impl Leaf {
    fn new(id: u32, width: f32, height: f32) -> Self {
        Self {
            color: state(color(id)),
            size: state(Size::new(width, height)),
            rigid: false,
        }
    }

    fn rigid(mut self) -> Self {
        self.rigid = true;
        self
    }
}

impl View for Leaf {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |leaf| LeafObject {
                color: leaf.color.get(),
                wish: leaf.size.get(),
                size: Size::ZERO,
                rigid: leaf.rigid,
                resized: true,
            },
            |object, leaf| {
                object.resized = object.wish != leaf.size.get();
                let same = !object.resized && object.color == leaf.color.get();
                (object.wish, object.color) = (leaf.size.get(), leaf.color.get());
                if same {
                    UpdateResult::NoChange
                } else {
                    UpdateResult::Updated
                }
            },
            |_| Vec::new(),
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.size, &self.color]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct LeafObject {
    color: Color,
    wish: Size,
    size: Size,
    rigid: bool,
    resized: bool,
}

impl RenderObject for LeafObject {
    fn update_needs_layout(&self) -> bool {
        self.resized
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = match self.rigid {
            true => self.wish,
            false => constraints.constrain(self.wish),
        };
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, _: Point) -> bool {
        false
    }

    fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) {
        ctx.fill_rect(Rect::new(origin, self.size), self.color);
        let mark = Rect::from_xywh(origin.x + 2.5, origin.y + 1.5, 4.0, 3.0);
        if self.size.width >= 7.0 && self.size.height >= 5.0 {
            ctx.fill_rounded_rect(mark, 1.0, Color::WHITE);
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// A part of the tree that is described from a state.
#[derive(Clone)]
struct Described<T: Clone + 'static> {
    state: State<T>,
    body: Rc<dyn Fn(T) -> AnyView>,
}

fn described<T: Clone + 'static, V: View>(
    state: &State<T>,
    body: impl Fn(T) -> V + 'static,
) -> AnyView {
    AnyView::new(Described {
        state: state.clone(),
        body: Rc::new(move |value| AnyView::new(body(value))),
    })
}

impl<T: Clone + 'static> View for Described<T> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            Box::new((view.body)(view.state.get()))
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.state]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Clone)]
struct Model {
    order: State<Vec<u32>>,
    leaves: Vec<Leaf>,
    moved: State<f32>,
    turned: State<(f32, f32)>,
    faded: State<f32>,
    popover: State<bool>,
    text: State<String>,
    chosen: State<usize>,
    on: State<bool>,
}

impl Model {
    fn new() -> Self {
        Self {
            order: state((0..8).collect()),
            leaves: (0..ROWS).map(|id| Leaf::new(id, 40.0, 14.0)).collect(),
            moved: state(0.0),
            turned: state((0.0, 1.0)),
            faded: state(1.0),
            popover: state(false),
            text: state("text".to_owned()),
            chosen: state(1),
            on: state(false),
        }
    }

    fn select(&self) -> Select {
        let options = ["One", "Two", "Three", "Four"].map(str::to_owned);
        Select::new(options.to_vec(), self.chosen.clone()).width(80.0)
    }

    /// One of many kinds of rows.
    fn row(&self, id: u32, plain: bool) -> AnyView {
        let leaf = self.leaves[id as usize].clone();
        if plain && matches!(id, 1 | 4 | 5 | 6 | 9) {
            return AnyView::new(leaf.transition(Transition::opacity()).key(id));
        }
        let row = match id {
            // Beyond its place in the stack.
            0 | 7 => described(&self.moved, move |by| leaf.clone().offset(by, by / 4.0)),
            1 => AnyView::new(
                leaf.padding(3.0)
                    .glass(GlassMaterial::regular())
                    .corner_radius(6.0),
            ),
            2 => AnyView::new(
                (leaf.padding(3.0).surface_shadow(ElevationRole::Raised)).corner_radius(5.0),
            ),
            3 => described(&self.moved, move |by| {
                let inside = leaf.clone().offset(by, 3.0).frame(50.0, 18.0);
                inside.clip_radius(7.0)
            }),
            4 => described(&self.turned, move |(degrees, _)| {
                leaf.clone().rotation_effect(degrees)
            }),
            5 => described(&self.turned, move |(_, scale)| {
                leaf.clone().scale_effect(scale)
            }),
            6 => described(&self.faded, move |opacity| leaf.clone().opacity(opacity)),
            8 => described(&self.text, |text| Text::new(text).font_size(11.0)),
            9 => AnyView::new(Toggle::new(self.on.clone())),
            // Has no size, but its content does.
            10 => described(&self.moved, move |by| {
                leaf.clone().rigid().offset(by, 0.0).frame(0.0, 6.0)
            }),
            11 => described(&self.moved, move |by| {
                leaf.clone().offset(by, 0.0).repaint_boundary()
            }),
            12 => AnyView::new(leaf.border(Color::RED, 2.0).background(Color::GREEN)),
            _ => AnyView::new(leaf),
        };
        let transition = match id % 6 {
            0 => Transition::opacity(),
            1 => Transition::scale(0.5),
            2 => Transition::slide(),
            3 => Transition::rotation(40.0).combined(Transition::opacity()),
            4 => Transition::move_edge(Edge::Top),
            _ => Transition::identity(),
        };
        AnyView::new(row.transition(transition).key(id))
    }

    fn view(&self, parts: &[Part]) -> AnyView {
        let plain = parts.contains(&Part::Plain);
        let has = |part| {
            let is_plain = !matches!(
                part,
                Part::Panel | Part::Popover | Part::Select | Part::Turned | Part::Faded
            );
            parts.contains(&part) && (is_plain || !plain)
        };
        let mut above = Vec::new();
        if has(Part::Nested) {
            let wide: Vec<_> = (0..12).map(|id| Leaf::new(id, 30.0, 12.0)).collect();
            let wide = ScrollView::new(HStack::new(wide).spacing(4.0)).horizontal();
            above.push(AnyView::new(wide.frame(100.0, 16.0)));
        }
        if has(Part::Narrow) {
            let rows = LazyVStack::new(LAZY_ROWS, 12.0, |index| {
                Leaf::new(index as u32, 60.0, 10.0).frame(60.0, 10.0)
            });
            let column = VStack::new((rows,)).frame_width(0.0);
            let beside = match plain {
                true => AnyView::new(Leaf::new(4, 80.0, 24.0)),
                false => AnyView::new(self.select()),
            };
            above.push(AnyView::new(HStack::new((column, beside)).spacing(20.0)));
        }
        let content = if has(Part::Sticky) {
            let rows = LazyVStack::new(LAZY_ROWS, 15.0, |index| {
                Leaf::new(index as u32, 60.0, 11.0).frame(80.0, 15.0)
            });
            let starts = (0..LAZY_ROWS).step_by(7);
            let rows = rows.section_headers(starts, 12.0, move |section| {
                let header = Leaf::new(section as u32 + 50, 90.0, 10.0);
                match plain {
                    true => AnyView::new(header),
                    false => AnyView::new(header.glass(GlassMaterial::regular())),
                }
            });
            AnyView::new(rows)
        } else {
            let model = self.clone();
            described(&self.order, move |order| {
                let rows: Vec<_> = order.iter().map(|&id| model.row(id, plain)).collect();
                VStack::new(rows).spacing(3.0)
            })
        };
        above.push(content);
        let list = match above.len() {
            1 => ScrollView::new(above.remove(0)),
            _ => ScrollView::new(AnyView::new(VStack::new(above).spacing(4.0))),
        };
        let list = list.sticky_headers(has(Part::Sticky));
        let mut list = AnyView::new(list.frame(150.0, 110.0));
        if has(Part::Clip) {
            let (clip, radius) = CLIP;
            let list_in_clip = list.frame(clip.size.width, clip.size.height);
            list = AnyView::new(list_in_clip.clip_radius(radius));
        }
        if has(Part::Turned) {
            list = described(&self.turned, move |(degrees, scale)| {
                let list = list.clone().rotation_effect(degrees / 4.0);
                list.scale_effect(scale)
            });
        }
        if has(Part::Faded) {
            list = described(&self.faded, move |opacity| list.clone().opacity(opacity));
        }
        let mut layers = vec![AnyView::new(list.padding(6.0))];
        if has(Part::Panel) {
            let panel = Leaf::new(3, 20.0, 10.0)
                .padding(8.0)
                .glass(GlassMaterial::regular());
            let panel = panel.corner_radius(9.0).offset(70.5, 60.0);
            layers.push(AnyView::new(panel));
        }
        if has(Part::Popover) {
            let content = Leaf::new(5, 40.0, 30.0);
            let opener = Leaf::new(6, 16.0, 16.0)
                .popover(self.popover.clone(), move || content.clone().padding(6.0));
            layers.push(AnyView::new(opener.offset(180.0, 40.0)));
        }
        if has(Part::Glimpse) {
            layers.push(described(&self.popover, |is_glass| {
                let panel = Leaf::new(3, 20.0, 10.0).padding(8.0);
                let panel = match is_glass {
                    true => AnyView::new(panel.glass(GlassMaterial::regular()).corner_radius(9.0)),
                    false => AnyView::new(panel),
                };
                panel.offset(70.5, 60.0)
            }));
        }
        if has(Part::Select) {
            let select = self.select();
            layers.push(described(&self.moved, move |by| {
                select.clone().offset(110.0, 120.0 - by)
            }));
        }
        if has(Part::Field) {
            let field = TextField::new(self.text.clone()).autofocus(true);
            layers.push(AnyView::new(field.frame(90.0, 28.0).offset(8.0, 140.0)));
        }
        let layers = ZStack::new(layers).alignment(Alignment::TopLeading);
        AnyView::new(layers.alignment(Alignment::TopLeading))
    }
}

/// The scene in a window of its own.
pub struct Host {
    pub pipeline: RenderingPipeline,
    model: Model,
}

impl Host {
    pub fn new(parts: &[Part], scale: u32, backend: Box<dyn PaintBackend>) -> Self {
        static FONT: std::sync::Once = std::sync::Once::new();
        FONT.call_once(|| {
            scarlet_ui_core::graphics::set_default_font(include_bytes!(
                "../../../../examples/web-counter/assets/DejaVuSans.ttf"
            ))
            .unwrap();
        });
        let model = Model::new();
        let view = model.view(parts);
        Self::of(model, view, scale, backend)
    }

    /// A window with something else in it.
    pub fn with(view: AnyView, scale: u32, backend: Box<dyn PaintBackend>) -> Self {
        Self::of(Model::new(), view, scale, backend)
    }

    fn of(model: Model, view: AnyView, scale: u32, backend: Box<dyn PaintBackend>) -> Self {
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_scale_milli(scale);
        pipeline.set_paint_backend(backend);
        let window = Window::new("Random", view).decorated(false);
        let window = window.size(SIZE).background_color(Color::WHITE);
        let window = window.shadow(false).corner_radius(0.0);
        let window = window.content_safe_area(SafeAreaEdges::NONE);
        pipeline.set_root(window.create_element());
        pipeline.resize(SIZE);
        pipeline.layout_initial();
        Self { pipeline, model }
    }

    pub fn change(&mut self, change: Change) {
        let model = &self.model;
        let animation = Animation::linear(Duration::from_millis(80));
        let set = |animated: bool, order: Vec<u32>| {
            if animated {
                with_animation(animation, || model.order.set(order));
            } else {
                model.order.set(order);
            }
        };
        let mouse = match change {
            Change::Size(id, width, height) => {
                return model.leaves[id as usize].size.set(Size::new(width, height));
            }
            Change::Color(id) => {
                let state = &model.leaves[id as usize].color;
                let next = if state.get() == color(id) {
                    id + 77
                } else {
                    id
                };
                return state.set(color(next));
            }
            Change::Row(id, place, animated) => {
                let mut order = model.order.get();
                match order.iter().position(|it| *it == id) {
                    Some(at) => drop(order.remove(at)),
                    None => order.insert((place as usize).min(order.len()), id),
                }
                return set(animated, order);
            }
            Change::Reverse(animated) => {
                let mut order = model.order.get();
                order.reverse();
                return set(animated, order);
            }
            Change::Move(by) => return model.moved.set(by),
            Change::Turn(degrees, scale) => return model.turned.set((degrees, scale)),
            Change::Fade(opacity) => return model.faded.set(opacity),
            Change::Popover => return model.popover.set(!model.popover.get()),
            Change::Type(letter) => {
                model.text.update(|text| {
                    text.push(letter);
                });
                (self.pipeline).handle_event(&Event::Keyboard(KeyEvent::Char { c: letter }));
                return;
            }
            Change::Advance(milliseconds) => {
                (self.pipeline).advance_animations(Duration::from_millis(milliseconds));
                return;
            }
            Change::Scroll(x, y, delta_x, delta_y) => {
                // Always a gesture of its own, so that no clock is asked.
                let wheel = |delta_x, delta_y, phase| MouseEvent::Wheel {
                    x,
                    y,
                    delta_x,
                    delta_y,
                    phase,
                    source: ScrollSource::Trackpad,
                };
                let start = Event::Mouse(wheel(0.0, 0.0, WheelPhase::Started));
                self.pipeline.handle_event(&start);
                wheel(delta_x, delta_y, WheelPhase::Moved)
            }
            Change::Hover(x, y) => MouseEvent::Moved { x, y },
            Change::Click(x, y) => {
                let button = MouseButton::Left;
                (self.pipeline).handle_event(&Event::Mouse(MouseEvent::Moved { x, y }));
                (self.pipeline).handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
                    button,
                    x,
                    y,
                    click_count: 1,
                }));
                MouseEvent::ButtonReleased {
                    button,
                    x,
                    y,
                    click_count: 1,
                }
            }
        };
        self.pipeline.handle_event(&Event::Mouse(mouse));
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.pipeline.teardown();
    }
}
