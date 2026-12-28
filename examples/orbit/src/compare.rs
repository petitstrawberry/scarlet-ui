//! All bodies side by side, ordered by whatever is measured.

use crate::{
    catalog::{BODIES, BodyId, SATURN},
    model::{Command, Model, spring},
    ui::{glass, pill, portrait},
    widgets::{INK, Meter, Tracked, dim, text_width},
};
use scarlet_ui::{prelude::*, vstack};
use scarlet_ui_macros::View;

pub struct Metric {
    pub name: &'static str,
    pub unit: &'static str,
    pub decimals: usize,
    pub note: &'static str,
    pub value: fn(BodyId) -> f32,
    /// The value that stands for an empty bar.
    pub zero: f32,
}

impl Metric {
    /// How long the bar is, from 0 to 1. Lengths follow the square root:
    /// next to the Sun nothing else would show otherwise.
    pub fn part(&self, body: BodyId) -> f32 {
        let above = |body| ((self.value)(body) - self.zero).max(0.0);
        let most = (0..BODIES.len()).map(above).fold(f32::MIN_POSITIVE, f32::max);
        (above(body) / most).sqrt()
    }

    /// The place of each body in the list, the largest first.
    pub fn ranks(&self) -> [usize; BODIES.len()] {
        let mut order: Vec<BodyId> = (0..BODIES.len()).collect();
        order.sort_by(|a, b| (self.value)(*b).total_cmp(&(self.value)(*a)));
        let mut ranks = [0; BODIES.len()];
        for (rank, body) in order.into_iter().enumerate() {
            ranks[body] = rank;
        }
        ranks
    }
}

pub const METRICS: [Metric; 6] = [
    Metric { name: "Size", unit: "km", decimals: 0, note: "Diameter at the equator", value: |b| BODIES[b].diameter_km, zero: 0.0 },
    Metric { name: "Distance", unit: "AU", decimals: 2, note: "Mean distance from the Sun", value: |b| BODIES[b].au, zero: 0.0 },
    Metric { name: "Gravity", unit: "g", decimals: 2, note: "What you would weigh, if the Earth is 1", value: |b| BODIES[b].gravity, zero: 0.0 },
    Metric { name: "Heat", unit: "°C", decimals: 0, note: "Mean temperature, with bars from absolute zero", value: |b| BODIES[b].temperature_c, zero: -273.15 },
    Metric { name: "Day", unit: "h", decimals: 1, note: "From one noon to the next, or one turn of the Sun", value: |b| BODIES[b].day_hours, zero: 0.0 },
    Metric { name: "Moons", unit: "", decimals: 0, note: "Known moons", value: |b| BODIES[b].moons as f32, zero: 0.0 },
];

#[derive(View, Clone)]
#[view(body = content)]
pub struct Comparison {
    pub model: Model,
    pub open: State<bool>,
    pub metric: State<usize>,
    /// How many bars have started to grow.
    pub bars: State<usize>,
    pub hot: State<Option<&'static str>>,
    pub size: State<Size>,
}

impl Comparison {
    const PADDING: f32 = 24.0;

    fn row(&self, body: BodyId, rank: usize, metric: &Metric, width: f32, height: f32) -> impl View + Clone + 'static + use<> {
        let about = &BODIES[body];
        let hot = self.hot.get() == Some(about.name);
        let here = self.model.selected.get() == Some(body);
        let (go, enter, leave) = (self.model.clone(), self.hot.clone(), self.hot.clone());
        let side = height - 10.0;
        let name = 8.0 + side + 12.0;
        let start = name + 82.0;
        let value = 104.0;
        let grown = rank < self.bars.get();
        let bar = if grown { (metric.part(body) * (width - start - value - 12.0)).max(4.0) } else { 4.0 };
        // Rows further down take a little longer, so that they do not move as one.
        let motion = spring(640 + 50 * rank as u64, 0.74);
        ZStack::new((
            Spacer::new()
                .frame(width, height - 4.0)
                .background(if here { about.color().with_opacity(0.20) } else { dim(if hot { 0.12 } else { 0.0 }) })
                .clip_radius(13.0)
                .offset(0.0, 2.0),
            portrait(body, if body == SATURN { side * 1.25 } else { side * 0.9 })
                .frame(side, side)
                .scale_effect(if hot { 1.22 } else { 1.0 })
                .animation(spring(420, 0.55), hot)
                .offset(8.0, 5.0),
            Text::new(about.name)
                .font_size(14.0)
                .weight(FontWeight::Semibold)
                .color(INK)
                .offset(name, (height - 18.0) * 0.5),
            Spacer::new()
                .frame(bar, 8.0)
                .background(about.color())
                .clip_radius(4.0)
                .animation(motion, bar.to_bits())
                .offset(start, height * 0.5 - 4.0),
            Meter { size: 14.0, frame: Size::new(value, 20.0), ..Meter::number((metric.value)(body), metric.decimals, metric.unit, value) }
                .offset(start + bar + 10.0, (height - 18.0) * 0.5)
                .opacity(if grown { 1.0 } else { 0.0 })
                .animation(motion, bar.to_bits()),
        ))
        .alignment(Alignment::TopLeading)
        .frame(width, height)
        .on_click(move || {
            go.compare(false);
            go.run(Command::Visit(body));
        })
        .on_hover(move || enter.set(Some(about.name)))
        .on_exit(move || {
            if leave.get() == Some(about.name) {
                leave.set(None);
            }
        })
        .accessibility_label(format!("Fly to {}", about.name))
        .accessibility_role(AccessibilityRole::Button)
        .offset(0.0, rank as f32 * height)
        .animation(motion, rank)
        .key(body)
    }

    fn choices(&self, width: f32) -> impl View + Clone + 'static {
        let per_row = if width < 560.0 { 3 } else { METRICS.len() };
        let side = (width - 6.0 * (per_row - 1) as f32) / per_row as f32;
        let chosen = self.metric.get();
        let buttons: Vec<_> = METRICS
            .iter()
            .enumerate()
            .map(|(i, metric)| {
                let model = self.model.clone();
                let on = i == chosen;
                let fill = if on { INK.with_opacity(0.94) } else { dim(0.08) };
                let ink = if on { Color::rgb_f32(0.06, 0.06, 0.10) } else { dim(0.85) };
                pill(&self.model, metric.name, metric.name, None, Size::new(side, 34.0), fill, ink, move || model.measure(i))
                    .offset((i % per_row) as f32 * (side + 6.0), (i / per_row) as f32 * 40.0)
            })
            .collect();
        let lines = METRICS.len().div_ceil(per_row) as f32;
        ZStack::new(buttons).alignment(Alignment::TopLeading).frame(width, lines * 40.0 - 6.0)
    }

    fn content(&self) -> impl View + Clone + 'static {
        let size = self.size.get();
        let shown = self.open.get().then(|| {
            let outer = (size.width - 28.0).min(720.0);
            let width = outer - Self::PADDING * 2.0;
            let metric = &METRICS[self.metric.get()];
            let ranks = metric.ranks();
            // Everything but the rows takes about 210.
            let height = ((size.height - 28.0 - 218.0) / BODIES.len() as f32).clamp(36.0, 46.0);
            let rows: Vec<_> = (0..BODIES.len()).map(|body| self.row(body, ranks[body], metric, width, height)).collect();
            let (close, away) = (self.model.clone(), self.model.clone());
            let title = "The whole family";
            let panel = glass(
                vstack! {
                    ZStack::new((
                        vstack! {
                            Text::new(title).font_size(26.0).weight(FontWeight::Bold).color(INK),
                            Text::new(metric.note).font_size(12.5).color(dim(0.62)),
                        }
                        .spacing(3.0)
                        .alignment(Alignment::Leading),
                        pill(&self.model, "close", "Close", Some(Icon::X), Size::new(34.0, 34.0), dim(0.10), INK, move || close.compare(false))
                            .offset(width - 34.0, 0.0),
                    ))
                    .alignment(Alignment::TopLeading)
                    .frame(width, 52.0),
                    self.choices(width),
                    ZStack::new(rows).alignment(Alignment::TopLeading).frame(width, height * BODIES.len() as f32),
                    Tracked { text: "Pick one to fly there".into(), size: 11.0, tracking: 0.6, color: dim(0.45) },
                }
                .spacing(14.0)
                .padding(Self::PADDING),
                30.0,
            )
            // Nothing happens beside the rows, least of all to what is behind.
            .on_click(|| {});
            debug_assert!(text_width(title, 26.0) < width - 40.0);
            ZStack::new((
                Spacer::new()
                    .frame(size.width, size.height)
                    .background(Color::rgba_f32(0.0, 0.0, 0.02, 0.50))
                    .on_click(move || away.compare(false))
                    .accessibility_hidden(true),
                panel,
            ))
            .frame(size.width, size.height)
            .transition(Transition::opacity().combined(Transition::scale(0.94)))
            .key("compare")
        });
        shown
    }
}
