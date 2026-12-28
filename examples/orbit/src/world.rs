//! Time, camera and special effects: everything that moves with each frame.
//!
//! The springs are the `AnimatedValue`s that the modifiers of the framework use.
//! Here they are advanced by hand, once for each frame that was presented.

use crate::{
    catalog::{BODIES, BodyId, SUN},
    math::{Camera, Vec3, add, length, lerp, nearest_turn, normalize, scale, smoothstep, sub},
    scene::{self, SUNNY_SIDE, Shot},
};
use scarlet_ui::prelude::*;
use std::{sync::Arc, time::Duration};

pub const HISTORY: usize = 90;
/// What the camera shows when it follows no body.
const OVERVIEW: [f32; 3] = [0.9, 0.44, 4.12];

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

/// Settings that change what is drawn.
#[derive(Clone, PartialEq)]
pub struct Layers {
    pub orbits: bool,
    pub labels: bool,
    pub asteroids: bool,
    pub telemetry: bool,
    pub drift: bool,
}

impl Default for Layers {
    fn default() -> Self {
        Self {
            orbits: true,
            labels: true,
            asteroids: true,
            telemetry: false,
            drift: true,
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct Label {
    pub body: BodyId,
    pub at: Point,
    /// Of the body on the screen.
    pub radius: f32,
    pub opacity: f32,
}

/// What the overlay and the live texts show of one frame.
#[derive(Clone, Default)]
pub struct Hud {
    pub labels: Vec<Label>,
    pub focus: Option<(Label, f32)>,
    pub hover: Option<BodyId>,
    pub flash: f32,
    pub flight: Option<Instruments>,
    pub route: Vec<BodyId>,
    pub days: f64,
    pub rate: f32,
    pub frame_times: Vec<f32>,
    pub draws: usize,
    pub triangles: usize,
}

/// A flight from one body to another.
struct Path {
    from: Option<BodyId>,
    to: BodyId,
    /// The body that the start moves along with.
    near: Option<BodyId>,
    start: Vec3,
    look: [f32; 2],
    elapsed: f32,
    seconds: f32,
    speed: f32,
}

impl Path {
    fn eased(&self) -> f32 {
        let t = (self.elapsed / self.seconds).clamp(0.0, 1.0);
        t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
    }
}

/// Yaw and pitch of a camera that is in this direction from what it looks at.
fn angles(back: Vec3) -> [f32; 2] {
    [back[2].atan2(back[0]), back[1].clamp(-1.0, 1.0).asin()]
}
fn direction([yaw, pitch]: [f32; 2]) -> Vec3 {
    [pitch.cos() * yaw.cos(), pitch.sin(), pitch.cos() * yaw.sin()]
}

/// What the instruments show during a flight.
#[derive(Clone, Copy)]
pub struct Instruments {
    pub from: Option<BodyId>,
    pub to: BodyId,
    pub progress: f32,
    pub seconds: f32,
    pub opacity: f32,
}

pub struct World {
    size: Size,
    seconds: f32,
    days: f64,
    rate: AnimatedValue<f32>,
    pub layers: Layers,

    focus: Option<BodyId>,
    /// Yaw relative to the azimuth of the focused body, pitch, and the
    /// logarithm of the distance, so that zooming feels the same everywhere.
    rig: AnimatedValue<[f32; 3]>,
    /// From the focused body to the point that is looked at.
    offset: AnimatedValue<[f32; 3]>,
    flight: AnimatedValue<f32>,
    leap: f32,
    shift: AnimatedValue<[f32; 2]>,
    lock: AnimatedValue<f32>,

    /// What the pointer added, and where it is going.
    user: [f32; 3],
    goal: [f32; 3],
    fling: [f32; 2],
    dragging: bool,

    flight_path: Option<Path>,
    /// The flight plan, to draw it between the planets.
    pub route: Vec<BodyId>,
    flash: AnimatedValue<f32>,
    nova: AnimatedValue<f32>,
    hover: Option<BodyId>,
    /// How much of each name is there. Names make room for each other.
    names: [f32; BODIES.len()],
    shot: Option<Shot>,
    frame_times: Vec<f32>,
    /// Draws and triangles of the frame before.
    pub load: (usize, usize),
}

impl World {
    pub fn new(size: Size) -> Self {
        Self {
            size,
            seconds: 0.0,
            days: 0.0,
            rate: AnimatedValue::new(0.0),
            layers: Layers::default(),
            focus: None,
            // Begins close to the Sun, for the opening.
            rig: AnimatedValue::new([-0.9, 0.05, 1.75]),
            offset: AnimatedValue::new([0.0; 3]),
            flight: AnimatedValue::new(1.0),
            leap: 0.0,
            shift: AnimatedValue::new([0.0; 2]),
            lock: AnimatedValue::new(1.0),
            user: [0.0; 3],
            goal: [0.0; 3],
            fling: [0.0; 2],
            dragging: false,
            flight_path: None,
            route: Vec::new(),
            flash: AnimatedValue::new(0.0),
            nova: AnimatedValue::new(0.0),
            hover: None,
            names: [0.0; BODIES.len()],
            shot: None,
            frame_times: Vec::new(),
            load: (0, 0),
        }
    }

    pub fn resize(&mut self, size: Size) {
        if size.width >= 1.0 && size.height >= 1.0 {
            self.size = size;
        }
    }

    fn center(&self, focus: Option<BodyId>) -> Vec3 {
        scene::position(focus.unwrap_or(SUN), self.days, self.nova.value())
    }
    fn azimuth(&self, focus: Option<BodyId>) -> f32 {
        focus.filter(|body| *body != SUN).map_or(0.0, |body| scene::azimuth(body, self.days))
    }
    fn close_up(body: BodyId) -> f32 {
        let distance = if body == SUN { 4.4 } else { 5.0 };
        (BODIES[body].radius * distance).ln()
    }

    /// Opening shot: from the surface of the Sun out to all planets.
    pub fn reveal(&mut self) {
        self.rig.retarget(OVERVIEW, Some(Animation::spring(ms(5200), 1.0)));
        self.rate.retarget(4.0, Some(Animation::ease_in(ms(2600))));
    }

    /// Fly to a body, or to where all of them are seen.
    pub fn look_at(&mut self, focus: Option<BodyId>) {
        self.leave_path();
        if focus == self.focus {
            // Only undo what the pointer did.
            self.goal = [0.0; 3];
            return;
        }
        let target = add(self.center(self.focus), self.offset.value());
        let rig = self.displayed_rig();
        let absolute = rig[0] + self.azimuth(self.focus);
        let to = self.center(focus);
        self.leap = (length(sub(to, target)) / 60.0).min(0.7);
        self.focus = focus;
        let goal = self.resting_rig();
        let yaw = nearest_turn(absolute - self.azimuth(focus), goal[0]);
        self.rig = AnimatedValue::new([yaw, rig[1], rig[2]]);
        self.offset = AnimatedValue::new(sub(target, to));
        self.clear_input();
        let travel = Animation::spring(ms(2400), 1.0);
        self.rig.retarget(goal, Some(travel));
        self.offset.retarget([0.0; 3], Some(travel));
        self.flight = AnimatedValue::new(0.0);
        self.flight.retarget(1.0, Some(Animation::ease_in_out(ms(1700))));
        self.lock_on();
    }

    /// Travel through the scene to a body, from wherever the camera is.
    /// Returns how long that takes.
    pub fn fly_to(&mut self, to: BodyId, from: Option<BodyId>) -> Duration {
        let Some(camera) = self.shot.as_ref().map(|shot| shot.camera) else {
            return Duration::ZERO;
        };
        let near = self.focus.or(from);
        let away = length(sub(camera.eye, self.center(Some(to))));
        // Longer for what is farther, but never a wait.
        let seconds = 3.4 + 1.25 * (1.0 + away / 5.0).ln();
        self.flight_path = Some(Path {
            from,
            to,
            near,
            start: sub(camera.eye, self.center(near)),
            look: angles(camera.back),
            elapsed: 0.0,
            seconds,
            speed: 0.0,
        });
        self.focus = None;
        self.clear_input();
        Duration::from_secs_f32(seconds)
    }

    /// Give the camera back to the springs, looking just as it does now.
    fn leave_path(&mut self) {
        let Some(path) = self.flight_path.take() else { return };
        let Some(camera) = self.shot.as_ref().map(|shot| shot.camera) else { return };
        let distance = length(sub(camera.eye, self.center(Some(path.to)))).max(1.0);
        let target = sub(camera.eye, scale(camera.back, distance));
        let [yaw, pitch] = angles(camera.back);
        let sway = self.sway();
        self.focus = None;
        self.rig = AnimatedValue::new([yaw - sway[0], pitch - sway[1], distance.ln() - self.portrait()]);
        self.offset = AnimatedValue::new(sub(target, self.center(None)));
        self.flight = AnimatedValue::new(1.0);
        self.clear_input();
        // Even when the next goal is the whole system, it has to be flown to.
        self.rig.retarget(OVERVIEW, Some(Animation::spring(ms(2400), 1.0)));
        self.offset.retarget([0.0; 3], Some(Animation::spring(ms(2400), 1.0)));
    }

    /// Each body is approached in its own way: yaw, pitch and distance on
    /// arrival, and those that the camera then drifts to.
    fn arrival(body: BodyId) -> [[f32; 3]; 2] {
        let s = SUNNY_SIDE;
        let [near, rest] = match body {
            // Low over the fire.
            SUN => [[0.1, 0.03, 2.5], [0.9, 0.26, 4.4]],
            1 => [[s + 1.5, 0.05, 2.5], [s + 0.1, 0.20, 5.0]],
            2 => [[s - 1.2, 0.75, 3.2], [s, 0.18, 5.0]],
            // Out of the night into a sunrise.
            3 => [[s + 2.35, 0.10, 2.7], [s + 0.25, 0.20, 4.8]],
            4 => [[s - 0.7, -0.45, 2.6], [s, 0.20, 4.8]],
            5 => [[s + 1.0, 0.02, 2.2], [s - 0.1, 0.12, 4.6]],
            // Along the rings, then above them.
            6 => [[s - 0.9, 0.10, 2.9], [s + 0.35, 0.46, 6.2]],
            7 => [[s + 1.3, -0.40, 3.0], [s, 0.22, 5.0]],
            // The Sun is only a bright star behind the last planet.
            _ => [[s + 2.7, 0.10, 3.2], [s + 0.6, 0.22, 5.0]],
        };
        [near, rest].map(|[yaw, pitch, distance]| [yaw, pitch, (BODIES[body].radius * distance).ln()])
    }

    fn sway(&self) -> [f32; 2] {
        let on = if self.layers.drift { 1.0 } else { 0.0 };
        [on * 0.16 * (self.seconds * 0.11).sin(), on * 0.035 * (self.seconds * 0.17).sin()]
    }
    /// How much farther away the camera is in a tall window.
    fn portrait(&self) -> f32 {
        (1.35 * self.size.height / self.size.width).max(1.0).ln() * 0.8
    }

    /// Where the path of a flight ends: the eye, and the way it looks.
    fn landing(&self, path: &Path) -> (Vec3, [f32; 2]) {
        let [yaw, pitch, distance] = Self::arrival(path.to)[0];
        let sway = self.sway();
        let look = [yaw + self.azimuth(Some(path.to)) + sway[0], pitch + sway[1]];
        let eye = add(self.center(Some(path.to)), scale(direction(look), (distance + self.portrait()).exp()));
        (eye, look)
    }

    fn eye_on(&self, path: &Path, t: f32) -> Vec3 {
        let start = add(self.center(path.near), path.start);
        let (end, look) = self.landing(path);
        let way = sub(end, start);
        let long = length(way);
        // Out sideways, and in along the line of sight.
        let side = normalize([way[2], 0.0, -way[0] + 1e-4]);
        let first = add(add(start, scale(way, 0.30)), add(scale(side, long * 0.16), [0.0, long * 0.05, 0.0]));
        let second = add(end, scale(direction(look), long * 0.28));
        let mut eye = scene::curve(start, first, second, end, t);
        // Past other bodies instead of through them.
        for body in 0..BODIES.len() {
            let center = self.center(Some(body));
            let off = sub(eye, center);
            let room = BODIES[body].radius * 1.9;
            let distance = length(off).max(1e-3);
            if distance < room {
                eye = add(center, scale(off, room / distance));
            }
        }
        eye
    }

    fn advance_path(&mut self, dt: f32) {
        let Some(mut path) = self.flight_path.take() else { return };
        let before = self.eye_on(&path, path.eased());
        path.elapsed += dt;
        if path.elapsed >= path.seconds {
            let [near, rest] = Self::arrival(path.to);
            self.focus = Some(path.to);
            self.offset = AnimatedValue::new([0.0; 3]);
            self.flight = AnimatedValue::new(1.0);
            self.leap = 0.0;
            self.rig = AnimatedValue::new(near);
            self.rig.retarget(rest, Some(Animation::spring(ms(6500), 1.0)));
            self.clear_input();
            self.lock_on();
            return;
        }
        if dt > 0.0 {
            path.speed = length(sub(self.eye_on(&path, path.eased()), before)) / dt;
        }
        // Looking around ends before the arrival, which has its own view.
        let free = 1.0 - smoothstep(0.65, 0.95, path.elapsed / path.seconds);
        for i in 0..2 {
            self.goal[i] *= lerp(0.90, 1.0, free);
            self.user[i] = self.user[i].clamp(-3.0 * free, 3.0 * free);
        }
        self.flight_path = Some(path);
    }

    fn resting_rig(&self) -> [f32; 3] {
        match self.focus {
            None => OVERVIEW,
            Some(SUN) => [0.6, 0.16, Self::close_up(SUN)],
            Some(body) => [SUNNY_SIDE, 0.24, Self::close_up(body)],
        }
    }
    fn lock_on(&mut self) {
        self.lock = AnimatedValue::new(0.0);
        self.lock.retarget(1.0, Some(Animation::spring(ms(1500), 0.62)));
    }
    fn clear_input(&mut self) {
        self.user = [0.0; 3];
        self.goal = [0.0; 3];
        self.fling = [0.0; 2];
    }

    pub fn set_rate(&mut self, days_per_second: f32) {
        self.rate.retarget(days_per_second, Some(Animation::ease_out(ms(700))));
    }
    /// Move the middle of the picture, in fractions of half the window.
    pub fn set_shift(&mut self, shift: [f32; 2]) {
        self.shift.retarget(shift, Some(Animation::spring(ms(1100), 1.0)));
    }

    pub fn explode(&mut self) {
        self.nova.retarget(1.0, Some(Animation::linear(ms(9000))));
    }
    /// Plays the explosion backward from wherever it is.
    pub fn rewind(&mut self) {
        self.nova.retarget(0.0, Some(Animation::ease_in_out(ms(3800))));
    }

    pub fn grab(&mut self) {
        self.dragging = true;
        self.fling = [0.0; 2];
    }
    pub fn drag(&mut self, dx: f32, dy: f32) {
        self.goal[0] += dx * 0.0062;
        self.goal[1] += dy * 0.0050;
        self.fling = [
            lerp(self.fling[0], dx * 0.0062 * 60.0, 0.4),
            lerp(self.fling[1], dy * 0.0050 * 60.0, 0.4),
        ];
    }
    pub fn release(&mut self) {
        self.dragging = false;
    }
    pub fn zoom(&mut self, amount: f32) {
        self.goal[2] += amount;
    }

    pub fn body_at(&self, at: Point) -> Option<BodyId> {
        let shot = self.shot.as_ref()?;
        (0..BODIES.len())
            .filter_map(|body| {
                let nova = self.nova.value();
                let (p, r, distance) = shot.outline(scene::position(body, self.days, nova), scene::radius(body, nova))?;
                let off = Point::new(p[0], p[1]).distance_to(at);
                (off < (r * 1.08).max(20.0)).then_some((body, distance))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(body, _)| body)
    }
    pub fn hover(&mut self, at: Option<Point>) {
        self.hover = at.and_then(|at| self.body_at(at));
    }

    fn displayed_rig(&self) -> [f32; 3] {
        let base = self.rig.value();
        let nearest = self.focus.map_or(3.6, |body| BODIES[body].radius * 1.55).ln();
        [
            base[0] + self.user[0],
            (base[1] + self.user[1]).clamp(-1.45, 1.45),
            (base[2] + self.user[2]).clamp(nearest, 5.1),
        ]
    }

    pub fn tick(&mut self, delta: Duration) -> (Shot, Arc<Hud>) {
        // After a pause of the window, go on instead of catching up.
        let real = delta.as_secs_f32();
        let delta = delta.min(ms(50));
        let dt = delta.as_secs_f32();
        self.seconds += dt;
        if real > 0.0 {
            self.frame_times.push(real * 1000.0);
            let excess = self.frame_times.len().saturating_sub(HISTORY);
            self.frame_times.drain(..excess);
        }
        for value in [
            &mut self.rate,
            &mut self.flight,
            &mut self.lock,
            &mut self.flash,
        ] {
            value.advance(delta);
        }
        let before = self.nova.value();
        self.nova.advance(delta);
        self.rig.advance(delta);
        self.offset.advance(delta);
        self.shift.advance(delta);
        let nova = self.nova.value();
        if scene::blast(before) == 0.0 && scene::blast(nova) > 0.0 {
            self.flash = AnimatedValue::new(1.0);
            self.flash.retarget(0.0, Some(Animation::ease_out(ms(1900))));
        }
        self.days += f64::from(self.rate.value() * dt);

        if !self.dragging {
            for i in 0..2 {
                self.goal[i] += self.fling[i] * dt;
                self.fling[i] *= (-dt * 3.2).exp();
            }
        }
        let base = self.rig.value();
        self.goal[1] = self.goal[1].clamp(-1.40 - base[1], 1.40 - base[1]);
        let nearest = self.focus.map_or(3.6, |body| BODIES[body].radius * 1.6).ln();
        self.goal[2] = self.goal[2].clamp(nearest - base[2].max(nearest), 5.0 - base[2].min(5.0));
        let follow = 1.0 - (-dt * 11.0).exp();
        for i in 0..3 {
            self.user[i] = lerp(self.user[i], self.goal[i], follow);
        }

        self.advance_path(dt);
        let shot = self.compose();
        let hud = Arc::new(self.hud(&shot, dt));
        self.shot = Some(shot.clone());
        (shot, hud)
    }

    fn compose(&self) -> Shot {
        let nova = self.nova.value();
        let [yaw, pitch, distance] = self.displayed_rig();
        let sway = self.sway();
        let t = self.seconds;
        let mut yaw = yaw + self.azimuth(self.focus) + sway[0];
        let mut pitch = pitch + sway[1];
        // Long flights go up and over instead of through everything.
        let progress = self.flight.value();
        let distance = distance + self.leap * (progress * std::f32::consts::PI).sin();
        // Trembling before the blast, a blow with it, and then a slow calming.
        let blast = scene::blast(nova);
        let tremor = 0.004 * smoothstep(0.08, 0.24, nova) * (1.0 - smoothstep(0.0, 0.05, blast))
            + 0.030 * smoothstep(0.0, 0.01, blast) * (-blast * 7.0).exp();
        yaw += tremor * ((t * 61.0).sin() + (t * 37.0).cos()) * 0.6;
        pitch += tremor * ((t * 53.0).cos() + (t * 71.0).sin()) * 0.6;
        // Step back to see the whole explosion.
        let distance = distance + 0.25 * smoothstep(0.0, 0.5, blast);
        let mut target = add(self.center(self.focus), self.offset.value());
        let mut distance = (distance + self.portrait()).exp();
        let mut warp = 0.0;
        let mut roll = 0.0;
        if let Some(path) = &self.flight_path {
            let t = path.eased();
            let eye = self.eye_on(path, t);
            let time = path.elapsed / path.seconds;
            // First ahead, then toward the goal, then as the arrival wants it.
            let ahead = angles(normalize(sub(eye, self.eye_on(path, (t + 0.06).min(1.0)))));
            let goal = angles(normalize(sub(eye, self.center(Some(path.to)))));
            let mut look = path.look;
            for (next, part) in [
                (ahead, smoothstep(0.02, 0.36, time)),
                (goal, smoothstep(0.26, 0.62, time)),
                (self.landing(path).1, smoothstep(0.88, 1.0, time)),
            ] {
                let turned = nearest_turn(next[0], look[0]);
                roll += (turned - look[0]).clamp(-0.8, 0.8) * part * (1.0 - part) * 0.5;
                look = [lerp(look[0], turned, part), lerp(look[1], next[1], part)];
            }
            yaw = look[0] - self.user[0];
            pitch = look[1] + self.user[1];
            // As near as the closest surface, which sets what is cut off.
            distance = (0..BODIES.len())
                .map(|body| length(sub(eye, self.center(Some(body)))) - BODIES[body].radius)
                .fold(60.0, f32::min)
                .max(0.4);
            pitch = pitch.clamp(-1.5, 1.5);
            target = sub(eye, scale(direction([yaw, pitch]), distance));
            warp = smoothstep(4.0, 38.0, path.speed) * 0.62;
        }
        let aspect = self.size.width / self.size.height;
        let shift = self.shift.value();
        Shot {
            camera: Camera::new(
                target,
                yaw,
                pitch.clamp(-1.5, 1.5),
                roll,
                distance,
                0.70 + 0.55 * warp * warp,
                aspect,
                shift,
            ),
            size: [self.size.width, self.size.height],
            days: self.days,
            seconds: self.seconds,
            nova,
            warp,
            focus: self.focus,
            orbits: self.layers.orbits,
            asteroids: self.layers.asteroids,
            route: self.route.clone(),
        }
    }

    fn hud(&mut self, shot: &Shot, dt: f32) -> Hud {
        let calm = 1.0 - smoothstep(0.0, 0.08, shot.blast());
        let mut focus = None;
        let mut labels: Vec<Label> = Vec::new();
        let mut taken: Vec<Rect> = Vec::new();
        for body in 0..BODIES.len() {
            let at = scene::position(body, shot.days, shot.nova);
            let Some((p, radius, distance)) = shot.outline(at, scene::radius(body, shot.nova)) else {
                continue;
            };
            // Names of planets behind the Sun or in front of the lens fade.
            let behind = (0..BODIES.len()).filter(|other| *other != body).any(|other| {
                shot.project(scene::position(other, shot.days, shot.nova)).is_some_and(|(q, d)| {
                    d < distance
                        && Point::new(p[0], p[1]).distance_to(Point::new(q[0], q[1]))
                            < shot.pixels(BODIES[other].radius, d)
                })
            });
            // Nor can they be read on the Sun.
            let start = Point::new(p[0] + radius + 24.0, p[1] - radius - 12.0);
            let glare = body != SUN && shot.project(self.center(None)).is_some_and(|(sun, d)| {
                let nearest = Point::new(sun[0].clamp(start.x, start.x + 56.0), sun[1].clamp(start.y, start.y + 18.0));
                nearest.distance_to(Point::new(sun[0], sun[1])) < shot.pixels(scene::radius(SUN, shot.nova), d) + 3.0
            });
            let label = Label {
                body,
                at: Point::new(p[0], p[1]),
                radius,
                opacity: calm * (1.0 - smoothstep(60.0, 110.0, radius)),
            };
            let place = Rect::from_xywh(start.x, start.y, 74.0, 18.0);
            let room = !behind && !glare && !taken.iter().any(|other| {
                (other.left() - place.left()).abs() < place.width() && (other.top() - place.top()).abs() < place.height()
            });
            if room && self.focus != Some(body) {
                taken.push(place);
            }
            let name = &mut self.names[body];
            *name = (*name + if room { dt } else { -dt } * 4.0).clamp(0.0, 1.0);
            let shown = *name;
            if self.focus == Some(body) {
                focus = Some((Label { opacity: calm, ..label }, self.lock.value()));
            } else if self.layers.labels && label.opacity * shown > 0.01 {
                labels.push(Label { opacity: label.opacity * shown, ..label });
            }
        }
        Hud {
            labels,
            focus,
            hover: self.hover,
            flash: self.flash.value(),
            flight: self.flight_path.as_ref().map(|path| {
                let time = path.elapsed / path.seconds;
                Instruments {
                    from: path.from,
                    to: path.to,
                    progress: path.eased(),
                    seconds: path.seconds - path.elapsed,
                    opacity: smoothstep(0.05, 0.2, time) * (1.0 - smoothstep(0.86, 0.97, time)),
                }
            }),
            route: self.route.clone(),
            days: self.days,
            rate: self.rate.value(),
            frame_times: if self.layers.telemetry { self.frame_times.clone() } else { Vec::new() },
            draws: self.load.0,
            triangles: self.load.1,
        }
    }
}

/// Day and month of the calendar that the scene runs on.
pub fn date(days: f64) -> String {
    const MONTHS: [(&str, i64); 12] = [
        ("JAN", 31),
        ("FEB", 28),
        ("MAR", 31),
        ("APR", 30),
        ("MAY", 31),
        ("JUN", 30),
        ("JUL", 31),
        ("AUG", 31),
        ("SEP", 30),
        ("OCT", 31),
        ("NOV", 30),
        ("DEC", 31),
    ];
    let days = days.max(0.0) as i64;
    let (year, mut rest) = (2027 + days / 365, days % 365);
    for (name, length) in MONTHS {
        if rest < length {
            return format!("{:02} {name} {year}", rest + 1);
        }
        rest -= length;
    }
    unreachable!("a year has 365 days")
}
