//! The Sun and the planets: true figures to read, and shapes to draw.
//!
//! The figures are those of the real bodies. The scene brings the orbits and
//! sizes closer together, since nothing would be visible at one scale.

use scarlet_ui::prelude::Color;

/// Index into [`BODIES`].
pub type BodyId = usize;

pub const SUN: BodyId = 0;
pub const EARTH: BodyId = 3;
pub const JUPITER: BodyId = 5;
pub const SATURN: BodyId = 6;

pub struct Body {
    pub name: &'static str,
    pub kind: &'static str,
    /// Inline Markdown. `body:` links lead to other bodies.
    pub story: &'static str,
    pub accent: [f32; 3],

    /// Mean distance from the Sun in astronomical units.
    pub au: f32,
    pub diameter_km: f32,
    /// Surface gravity compared with that of the Earth.
    pub gravity: f32,
    pub temperature_c: f32,
    pub day_hours: f32,
    pub year_days: f32,
    pub moons: u32,

    /// Size, orbit and axis in the units of the scene.
    pub radius: f32,
    pub orbit: f32,
    pub tilt: f32,
    pub incline: f32,
    /// Where on its orbit the body starts, in radians.
    pub start: f32,
}

impl Body {
    pub fn color(&self) -> Color {
        let [r, g, b] = self.accent;
        Color::rgb_f32(r, g, b)
    }
    /// Minutes that light takes from the Sun.
    pub fn light_minutes(&self) -> f32 {
        self.au * 8.317
    }
    /// Turns around the Sun for each day of the scene. Outer planets are sped up,
    /// or they would seem to stand still.
    pub fn orbit_rate(&self) -> f32 {
        if self.year_days == 0.0 {
            0.0
        } else {
            std::f32::consts::TAU / (365.25 * (self.year_days / 365.25).powf(0.62))
        }
    }
}

pub const BODIES: [Body; 9] = [
    Body {
        name: "Sun",
        kind: "Yellow dwarf star",
        story: "Holds **99.86%** of all mass in the system. Every second it turns *four million tonnes* of matter into light, and [Earth](body:3) catches less than a billionth of it.",
        accent: [1.0, 0.62, 0.25],
        au: 0.0,
        diameter_km: 1_392_700.0,
        gravity: 27.9,
        temperature_c: 5_505.0,
        day_hours: 609.0,
        year_days: 0.0,
        moons: 0,
        radius: 3.1,
        orbit: 0.0,
        tilt: 0.12,
        incline: 0.0,
        start: 0.0,
    },
    Body {
        name: "Mercury",
        kind: "Scorched iron world",
        story: "The **fastest** planet, and barely larger than our Moon. Noon melts lead and midnight falls to −180 °C, because there is no air to keep the heat. Its neighbor [Venus](body:2) has the opposite problem.",
        accent: [0.80, 0.72, 0.66],
        au: 0.387,
        diameter_km: 4_879.0,
        gravity: 0.38,
        temperature_c: 167.0,
        day_hours: 4_222.6,
        year_days: 88.0,
        moons: 0,
        radius: 0.36,
        orbit: 6.2,
        tilt: 0.01,
        incline: 0.12,
        start: 2.5,
    },
    Body {
        name: "Venus",
        kind: "Runaway greenhouse",
        story: "Hotter than [Mercury](body:1) though twice as far out. It turns *backwards*, so slowly that a day lasts **longer than its year**, below clouds of sulfuric acid.",
        accent: [1.0, 0.78, 0.45],
        au: 0.723,
        diameter_km: 12_104.0,
        gravity: 0.91,
        temperature_c: 464.0,
        day_hours: 2_802.0,
        year_days: 224.7,
        moons: 0,
        radius: 0.62,
        orbit: 8.8,
        tilt: 3.09,
        incline: 0.06,
        start: 5.3,
    },
    Body {
        name: "Earth",
        kind: "Home",
        story: "The only place known to have **oceans, forests and user interfaces**. Its large Moon steadies the axis, and with it the seasons. Next stop outward: [Mars](body:4).",
        accent: [0.36, 0.70, 1.0],
        au: 1.0,
        diameter_km: 12_756.0,
        gravity: 1.0,
        temperature_c: 15.0,
        day_hours: 24.0,
        year_days: 365.25,
        moons: 1,
        radius: 0.68,
        orbit: 11.8,
        tilt: 0.41,
        incline: 0.0,
        start: 0.65,
    },
    Body {
        name: "Mars",
        kind: "Rusted desert",
        story: "Home of *Olympus Mons*, a volcano **two and a half times** as tall as Everest. Its thin air turns sunsets blue. Beyond it lie the asteroids, and then [Jupiter](body:5).",
        accent: [1.0, 0.47, 0.30],
        au: 1.524,
        diameter_km: 6_792.0,
        gravity: 0.38,
        temperature_c: -65.0,
        day_hours: 24.7,
        year_days: 687.0,
        moons: 2,
        radius: 0.48,
        orbit: 14.8,
        tilt: 0.44,
        incline: 0.05,
        start: 3.9,
    },
    Body {
        name: "Jupiter",
        kind: "King of the planets",
        story: "More than **twice as massive** as all other planets together. The Great Red Spot is a storm wider than [Earth](body:3) that has raged for centuries.",
        accent: [1.0, 0.73, 0.52],
        au: 5.203,
        diameter_km: 142_984.0,
        gravity: 2.53,
        temperature_c: -110.0,
        day_hours: 9.9,
        year_days: 4_331.0,
        moons: 97,
        radius: 2.0,
        orbit: 25.0,
        tilt: 0.055,
        incline: 0.03,
        start: 1.75,
    },
    Body {
        name: "Saturn",
        kind: "Lord of the rings",
        story: "Rings **280 000 km** wide and mostly *ten meters* thin, made of countless pieces of ice. Saturn itself is so light that it would float on water. [Jupiter](body:5) would not.",
        accent: [0.98, 0.84, 0.58],
        au: 9.537,
        diameter_km: 120_536.0,
        gravity: 1.07,
        temperature_c: -140.0,
        day_hours: 10.7,
        year_days: 10_747.0,
        moons: 274,
        radius: 1.65,
        orbit: 34.0,
        tilt: 0.466,
        incline: 0.04,
        start: 5.75,
    },
    Body {
        name: "Uranus",
        kind: "The one that fell over",
        story: "Rolls around the Sun **on its side**, so each pole has 42 years of day and then 42 years of night. Something the size of [Earth](body:3) may once have knocked it over.",
        accent: [0.55, 0.92, 0.94],
        au: 19.191,
        diameter_km: 51_118.0,
        gravity: 0.89,
        temperature_c: -195.0,
        day_hours: 17.2,
        year_days: 30_589.0,
        moons: 28,
        radius: 1.08,
        orbit: 42.0,
        tilt: 1.71,
        incline: 0.02,
        start: 4.6,
    },
    Body {
        name: "Neptune",
        kind: "Last blue outpost",
        story: "Found **with mathematics** before anyone saw it, from its pull on [Uranus](body:7). Winds of 2 100 km/h are the fastest in the system.",
        accent: [0.38, 0.52, 1.0],
        au: 30.069,
        diameter_km: 49_528.0,
        gravity: 1.14,
        temperature_c: -200.0,
        day_hours: 16.1,
        year_days: 59_800.0,
        moons: 16,
        radius: 1.04,
        orbit: 49.0,
        tilt: 0.494,
        incline: 0.05,
        start: 0.1,
    },
];
