//! The state of the application and everything a person can do with it.

use crate::{
    catalog::{BODIES, BodyId, SUN},
    compare::METRICS,
    scene::Shot,
    world::{Hud, Layers, World},
};
use scarlet_ui::{prelude::*, state::generate_state_id};
use std::{
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

pub fn state<T: Send + 'static>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}
pub fn spring(ms: u64, damping: f32) -> Animation {
    Animation::spring(Duration::from_millis(ms), damping)
}
fn later(ms: u64, action: impl FnOnce() + Send + 'static) {
    after(Duration::from_millis(ms), action).detach();
}

/// A place in the flight plan. The same body can be visited twice.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Stop {
    pub id: u32,
    pub body: BodyId,
}

/// What is dragged: a body from the dock, or a stop within the plan.
#[derive(Clone, Copy, PartialEq)]
pub struct Cargo {
    pub body: BodyId,
    pub stop: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Voyage {
    Idle,
    /// On the way to, or at, the stop with this index.
    Leg { index: usize, arrived: bool },
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Star {
    Calm,
    Dying,
    Gone,
}

/// Large words in the middle of the window.
#[derive(Clone, PartialEq, Default)]
pub struct Banner {
    pub title: String,
    pub subtitle: String,
    pub color: Color,
    /// How many letters have arrived.
    pub letters: usize,
    pub leaving: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Command {
    Visit(BodyId),
    Overview,
    GrandTour,
    Compare,
    Cinema,
    Pause,
    Telemetry,
    Supernova,
}

impl Command {
    pub fn all() -> Vec<Self> {
        let mut all: Vec<_> = (0..BODIES.len()).map(Self::Visit).collect();
        all.extend([
            Self::Overview,
            Self::GrandTour,
            Self::Compare,
            Self::Cinema,
            Self::Pause,
            Self::Telemetry,
            Self::Supernova,
        ]);
        all
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Visit(body) => BODIES[body].name,
            Self::Overview => "Show the whole system",
            Self::GrandTour => "Launch the grand tour",
            Self::Compare => "Compare all bodies",
            Self::Cinema => "Hide or show the controls",
            Self::Pause => "Stop or resume time",
            Self::Telemetry => "Frame telemetry",
            Self::Supernova => "Trigger a supernova",
        }
    }
    pub fn detail(self) -> &'static str {
        match self {
            Self::Visit(body) => BODIES[body].kind,
            Self::Overview => "Esc",
            Self::GrandTour => "G",
            Self::Compare => "C",
            Self::Cinema => "H",
            Self::Pause => "Space",
            Self::Telemetry => "T",
            Self::Supernova => "Please don't",
        }
    }
    pub fn icon(self) -> Icon {
        match self {
            Self::Visit(_) => Icon::Location,
            Self::Overview => Icon::ZoomOut,
            Self::GrandTour => Icon::Rocket,
            Self::Compare => Icon::Table,
            Self::Cinema => Icon::EyeOff,
            Self::Pause => Icon::PlayerPause,
            Self::Telemetry => Icon::ChartBar,
            Self::Supernova => Icon::Sun,
        }
    }
}

/// The size the window opens with.
pub const WINDOW: Size = Size::new(1360.0, 860.0);
pub const ROWS_IN_PALETTE: usize = 7;

#[derive(Clone)]
pub struct Model {
    world: Arc<Mutex<World>>,
    pub hud: State<Arc<Hud>>,
    pub size: State<Size>,
    /// How high the panel about a body turned out to be, with everything in it
    /// and in its compact form.
    pub full_height: State<f32>,
    pub compact_height: State<f32>,

    pub selected: State<Option<BodyId>>,
    /// How many rows of the panel about the body have come in.
    pub rows: State<usize>,
    pub controls: State<bool>,
    pub blown: State<bool>,
    pub dock_pointer: State<Option<f32>>,
    /// The control under the pointer.
    pub hot: State<Option<&'static str>>,

    pub route: State<Vec<Stop>>,
    pub dragged: State<Option<u32>>,
    pub targeted: State<bool>,
    pub voyage: State<Voyage>,
    pub banner: State<Option<Banner>>,

    pub palette: State<bool>,
    pub query: State<String>,
    pub cursor: State<usize>,

    pub table: State<bool>,
    pub metric: State<usize>,
    pub bars: State<usize>,
    pub options: State<bool>,
    pub layers: State<Layers>,
    pub glass: State<usize>,

    pub asking: State<bool>,
    pub star: State<Star>,
    pub paused: State<bool>,
    /// Position of the slider, from 0 to 1.
    pub speed: State<f32>,

    /// Outdated steps of an earlier sequence see another number and do nothing.
    voyages: Arc<AtomicU32>,
    banners: Arc<AtomicU32>,
    entrances: Arc<AtomicU32>,
    stops: Arc<AtomicU32>,
}

impl Model {
    pub fn new() -> Self {
        let mut world = World::new(WINDOW);
        let (_, hud) = world.tick(Duration::ZERO);
        Self {
            world: Arc::new(Mutex::new(world)),
            hud: state(hud),
            size: state(WINDOW),
            full_height: state(0.0),
            compact_height: state(326.0),
            selected: state(None),
            rows: state(0),
            controls: state(false),
            blown: state(false),
            dock_pointer: state(None),
            hot: state(None),
            route: state(Vec::new()),
            dragged: state(None),
            targeted: state(false),
            voyage: state(Voyage::Idle),
            banner: state(None),
            palette: state(false),
            query: state(String::new()),
            cursor: state(0),
            table: state(false),
            metric: state(0),
            bars: state(0),
            options: state(false),
            layers: state(Layers::default()),
            glass: state(2),
            asking: state(false),
            star: state(Star::Calm),
            paused: state(false),
            speed: state(0.32),
            voyages: Arc::default(),
            banners: Arc::default(),
            entrances: Arc::default(),
            stops: Arc::default(),
        }
    }

    pub fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Let time pass, and return what the next frame has to show.
    pub fn tick(&self, delta: Duration, load: (usize, usize)) -> Shot {
        let layers = self.layers.get();
        let route: Vec<_> = self.route.get().iter().map(|stop| stop.body).collect();
        let (shot, hud) = {
            let mut world = self.world();
            world.layers = layers;
            world.route = route;
            world.load = load;
            world.tick(delta)
        };
        self.hud.set(hud);
        shot
    }

    pub fn resize(&self, size: Size) {
        if self.size.get() != size {
            self.world().resize(size);
            self.size.set(size);
            self.aim();
        }
    }

    /// Take note of the height of the panel about a body.
    pub fn measured(&self, compact: bool, height: f32) {
        let known = if compact { &self.compact_height } else { &self.full_height };
        if known.get() != height {
            known.set(height);
        }
    }

    pub fn open(&self) {
        self.world().reveal();
        self.announce("Orbit", "A solar system made of ScarletUI", Color::rgb_f32(1.0, 0.45, 0.38), 3200);
        let model = self.clone();
        later(3000, move || model.show_controls(true));
    }

    pub fn show_controls(&self, shown: bool) {
        with_animation(spring(900, 0.80), || {
            self.blown.set(false);
            self.controls.set(shown);
        });
        self.aim();
    }

    /// Keep the body in the middle of what the panels leave free.
    fn aim(&self) {
        let size = self.size.get();
        let panel = self.selected.get().is_some() && self.controls.get();
        let shift = if !panel {
            [0.0, if self.controls.get() { 0.04 } else { 0.0 }]
        } else if size.width < 760.0 {
            [0.0, 0.34]
        } else if size.width < 1080.0 {
            [356.0 / size.width, 0.06]
        } else {
            [84.0 / size.width, 0.06]
        };
        self.world().set_shift(shift);
    }

    pub fn select(&self, body: Option<BodyId>) {
        self.world().look_at(body);
        self.present(body);
    }

    /// Show the panel about a body, one row after the other.
    fn present(&self, body: Option<BodyId>) {
        if self.selected.get() == body {
            return;
        }
        with_animation(spring(720, 0.82), || {
            self.selected.set(body);
            self.rows.set(0);
        });
        self.aim();
        let entrance = self.entrances.fetch_add(1, Ordering::Relaxed) + 1;
        for row in 1..=8 {
            let model = self.clone();
            later(130 + 65 * row as u64, move || {
                if model.entrances.load(Ordering::Relaxed) == entrance {
                    model.rows.set(row);
                }
            });
        }
    }

    pub fn step(&self, by: isize) {
        if self.table.get() {
            let count = METRICS.len() as isize;
            return self.measure((self.metric.get() as isize + by).rem_euclid(count) as usize);
        }
        if self.voyage.get() != Voyage::Idle && by > 0 {
            return self.next_leg();
        }
        if self.voyage.get() != Voyage::Idle || self.star.get() != Star::Calm {
            return;
        }
        let count = BODIES.len() as isize;
        let next = match self.selected.get() {
            Some(body) => (body as isize + by).rem_euclid(count),
            None if by > 0 => 1,
            None => count - 1,
        };
        self.select(Some(next as usize));
    }

    /// Escape: out of the innermost thing one is in.
    pub fn back(&self) {
        if self.palette.get() {
            self.open_palette(false);
        } else if self.table.get() {
            self.compare(false);
        } else if self.voyage.get() != Voyage::Idle {
            self.abort();
        } else if !self.controls.get() && self.star.get() == Star::Calm {
            self.show_controls(true);
        } else {
            self.select(None);
        }
    }

    // Time

    pub fn apply_speed(&self) {
        let speed = self.speed.get();
        let rate = if self.paused.get() { 0.0 } else { 40.0 * speed * speed };
        self.world().set_rate(rate);
    }
    pub fn toggle_time(&self) {
        self.paused.update(|paused| *paused = !*paused);
        self.apply_speed();
    }

    // Words

    pub fn announce(&self, title: &str, subtitle: &str, color: Color, hold: u64) {
        let banner = self.banners.fetch_add(1, Ordering::Relaxed) + 1;
        let count = title.chars().count();
        self.banner.set(Some(Banner {
            title: title.to_uppercase(),
            subtitle: subtitle.into(),
            color,
            letters: 0,
            leaving: false,
        }));
        let change = |ms: u64, change: fn(&mut Option<Banner>, usize), value: usize| {
            let model = self.clone();
            later(ms, move || {
                if model.banners.load(Ordering::Relaxed) == banner {
                    model.banner.update(|banner| change(banner, value));
                }
            });
        };
        for letter in 1..=count + 1 {
            let arrive = |banner: &mut Option<Banner>, letter| {
                if let Some(banner) = banner {
                    banner.letters = letter;
                }
            };
            change(60 + 62 * letter as u64, arrive, letter);
        }
        let leave = |banner: &mut Option<Banner>, _| {
            if let Some(banner) = banner {
                banner.leaving = true;
            }
        };
        change(hold, leave, 0);
        change(hold + 700, |banner, _| *banner = None, 0);
    }

    // Flight plan

    pub fn add_stop(&self, body: BodyId) {
        if self.route.get().len() >= 9 || self.voyage.get() != Voyage::Idle {
            return;
        }
        let id = self.stops.fetch_add(1, Ordering::Relaxed);
        with_animation(spring(620, 0.70), || self.route.update(|route| route.push(Stop { id, body })));
    }
    pub fn remove_stop(&self, id: u32) {
        with_animation(spring(480, 0.85), || {
            self.route.update(|route| route.retain(|stop| stop.id != id));
        });
    }
    pub fn clear_route(&self) {
        with_animation(spring(480, 0.85), || self.route.set(Vec::new()));
    }
    /// Move a stop to the place of another one.
    pub fn move_stop(&self, id: u32, to: u32) {
        with_animation(spring(420, 0.78), || {
            self.route.update(|route| {
                let from = route.iter().position(|stop| stop.id == id);
                let to = route.iter().position(|stop| stop.id == to);
                if let (Some(from), Some(to)) = (from, to) {
                    let stop = route.remove(from);
                    route.insert(to, stop);
                }
            });
        });
    }

    pub fn grand_tour(&self) {
        if self.voyage.get() != Voyage::Idle || self.star.get() != Star::Calm {
            return;
        }
        let route = (0..BODIES.len())
            .map(|body| Stop { id: self.stops.fetch_add(1, Ordering::Relaxed), body })
            .collect();
        with_animation(spring(700, 0.75), || self.route.set(route));
        self.launch();
    }

    pub fn launch(&self) {
        if self.route.get().is_empty() || self.voyage.get() != Voyage::Idle || self.star.get() != Star::Calm {
            return;
        }
        self.leg(0);
    }

    /// Go on without waiting, even in the middle of a flight.
    pub fn next_leg(&self) {
        if let Voyage::Leg { index, .. } = self.voyage.get() {
            self.leg(index + 1);
        }
    }

    fn during(&self, voyage: u32, ms: u64, action: impl FnOnce(&Self) + Send + 'static) {
        let model = self.clone();
        later(ms, move || {
            if model.voyages.load(Ordering::Relaxed) == voyage {
                action(&model);
            }
        });
    }

    fn leg(&self, index: usize) {
        let voyage = self.voyages.fetch_add(1, Ordering::Relaxed) + 1;
        let route = self.route.get();
        let Some(stop) = route.get(index).copied() else {
            return self.finish();
        };
        let from = index.checked_sub(1).map(|i| route[i].body);
        with_animation(spring(500, 0.9), || self.voyage.set(Voyage::Leg { index, arrived: false }));
        self.show_controls(false);
        self.present(None);
        let flight = self.world().fly_to(stop.body, from).as_millis() as u64;
        self.during(voyage, flight.saturating_sub(250), move |model| {
            with_animation(spring(500, 0.8), || model.voyage.set(Voyage::Leg { index, arrived: true }));
            model.show_controls(true);
            model.present(Some(stop.body));
        });
        self.during(voyage, flight + 6800, move |model| model.leg(index + 1));
    }

    fn finish(&self) {
        let distance = self.distance();
        self.end_voyage();
        self.select(None);
        self.announce(
            "Welcome back",
            &format!("{} astronomical units, and home for dinner", crate::widgets::grouped(distance, 1)),
            Color::rgb_f32(0.55, 0.95, 0.78),
            3600,
        );
    }
    pub fn abort(&self) {
        self.end_voyage();
        self.select(None);
    }
    fn end_voyage(&self) {
        self.voyages.fetch_add(1, Ordering::Relaxed);
        with_animation(spring(500, 0.9), || self.voyage.set(Voyage::Idle));
        self.show_controls(true);
    }

    /// Length of the flight plan in astronomical units.
    pub fn distance(&self) -> f32 {
        self.route
            .get()
            .windows(2)
            .map(|leg| (BODIES[leg[0].body].au - BODIES[leg[1].body].au).abs())
            .sum()
    }

    // The end of the world, and its undoing

    pub fn explode(&self) {
        if self.star.get() != Star::Calm {
            return;
        }
        self.end_voyage();
        self.select(None);
        self.star.set(Star::Dying);
        self.world().explode();
        // The wave tears the controls off the window.
        let model = self.clone();
        later(2160, move || {
            with_animation(spring(1500, 0.55), || model.blown.set(true));
        });
        let model = self.clone();
        later(7400, move || {
            if model.star.get() == Star::Dying {
                with_animation(spring(900, 0.7), || model.star.set(Star::Gone));
            }
        });
    }
    pub fn rewind(&self) {
        if self.star.get() != Star::Gone {
            return;
        }
        with_animation(spring(500, 0.9), || self.star.set(Star::Dying));
        self.world().rewind();
        let model = self.clone();
        later(3700, move || {
            model.star.set(Star::Calm);
            model.show_controls(true);
            model.announce("Good as new", "Every atom is back in its place", Color::rgb_f32(1.0, 0.72, 0.40), 2800);
        });
    }

    // Comparison

    pub fn compare(&self, open: bool) {
        with_animation(spring(520, 0.76), || {
            self.bars.set(0);
            self.hot.set(None);
            self.table.set(open);
        });
        if open {
            for row in 1..=BODIES.len() {
                let bars = self.bars.clone();
                later(120 + 45 * row as u64, move || bars.set(row));
            }
        }
    }
    pub fn measure(&self, metric: usize) {
        self.metric.set(metric);
    }

    // Command palette

    pub fn open_palette(&self, open: bool) {
        with_animation(spring(460, 0.78), || {
            self.query.set(String::new());
            self.cursor.set(0);
            self.palette.set(open);
        });
    }
    pub fn matches(&self) -> Vec<Command> {
        let query = self.query.get().trim().to_lowercase();
        let rank = |command: &Command| {
            let title = command.title().to_lowercase();
            if title.starts_with(&query) {
                Some(0)
            } else if title.contains(&query) {
                Some(1)
            } else {
                command.detail().to_lowercase().contains(&query).then_some(2)
            }
        };
        let mut found: Vec<_> = Command::all()
            .into_iter()
            .filter_map(|command| rank(&command).map(|rank| (rank, command)))
            .collect();
        found.sort_by_key(|(rank, _)| *rank);
        found.into_iter().map(|(_, command)| command).take(ROWS_IN_PALETTE).collect()
    }
    pub fn move_cursor(&self, by: isize) {
        let count = self.matches().len().max(1) as isize;
        self.cursor.update(|cursor| *cursor = (*cursor as isize + by).rem_euclid(count) as usize);
    }
    pub fn run_selected(&self) {
        if let Some(command) = self.matches().get(self.cursor.get()).copied() {
            self.run(command);
        }
    }
    pub fn run(&self, command: Command) {
        if self.palette.get() {
            self.open_palette(false);
        }
        let calm = self.star.get() == Star::Calm;
        match command {
            Command::Visit(body) if calm => {
                if self.voyage.get() != Voyage::Idle {
                    self.end_voyage();
                }
                self.select(Some(body));
            }
            Command::Overview if calm => self.select(None),
            Command::GrandTour => self.grand_tour(),
            Command::Compare if calm => self.compare(!self.table.get()),
            Command::Cinema if calm && self.voyage.get() == Voyage::Idle => {
                self.show_controls(!self.controls.get());
            }
            Command::Pause => self.toggle_time(),
            Command::Telemetry => self.layers.update(|layers| layers.telemetry = !layers.telemetry),
            Command::Supernova if calm => self.asking.set(true),
            _ => {}
        }
    }

    /// Follow a link in the story of a body.
    pub fn follow(&self, address: &str) {
        let body = address.strip_prefix("body:").and_then(|id| id.parse().ok());
        if let Some(body) = body.filter(|body| (SUN..BODIES.len()).contains(body)) {
            self.run(Command::Visit(body));
        }
    }
}
