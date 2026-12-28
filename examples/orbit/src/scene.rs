//! The solar system as retained meshes, and one frame of it as a list of draws.
//!
//! The canvas offers textured triangles with a tint, and no shaders. Light is
//! therefore geometry: a slightly larger black sphere, clear on the side that
//! faces the Sun, lies over each planet and turns with its orbit.

use crate::{
    catalog::{BODIES, BodyId, EARTH, JUPITER, SATURN, SUN},
    math::{
        Camera, IDENTITY, Mat4, Random, Vec3, add, at_depth, basis, dot, length, lerp, mul, normalize,
        rotation_x, rotation_y, rotation_z, scale, scaling, smoothstep, sub, transform, translation,
    },
    textures::{AIR_EDGE, Textures, direction},
};
use scarlet_ui::{
    SgfxCanvasDraw, SgfxCanvasFrame, SgfxCanvasVertex, SgfxMesh, SgfxMeshHandle, SgfxTexture,
    prelude::Color,
};
use std::{f32::consts::PI, f32::consts::TAU, sync::Arc};

const COLUMNS: usize = 96;
const ROWS: usize = 48;
/// When the collapse of the Sun turns into the explosion.
const BLAST: f32 = 0.24;
const RING_INNER: f32 = 1.22;
const RING_OUTER: f32 = 2.32;

/// What one frame shows.
#[derive(Clone)]
pub struct Shot {
    pub camera: Camera,
    pub size: [f32; 2],
    pub days: f64,
    /// Seconds since the start, for motion that does not follow the calendar.
    pub seconds: f32,
    /// 0 is a healthy Sun, 1 is a white dwarf in a cloud of debris.
    pub nova: f32,
    /// 0 is at rest, 1 is as fast as it gets.
    pub warp: f32,
    pub focus: Option<BodyId>,
    pub orbits: bool,
    pub asteroids: bool,
    /// Bodies to connect with a line, in this order.
    pub route: Vec<BodyId>,
}

impl Shot {
    /// How far the blast has come, from 0 to 1.
    pub fn blast(&self) -> f32 {
        blast(self.nova)
    }
    /// Where a point is seen, in logical pixels, and how far away it is.
    pub fn project(&self, p: Vec3) -> Option<([f32; 2], f32)> {
        let [x, y, _, w] = transform(&self.camera.view_projection, p);
        (w > 0.05).then(|| {
            let point = [
                (x / w * 0.5 + 0.5) * self.size[0],
                (0.5 - y / w * 0.5) * self.size[1],
            ];
            (point, w)
        })
    }
    /// About the radius in logical pixels of a sphere at this distance, for
    /// what need not be exact. See [`Shot::outline`].
    pub fn pixels(&self, radius: f32, distance: f32) -> f32 {
        // The second row of the projection is the up vector times its focal length.
        let m = &self.camera.sky_projection;
        let focal = length([m[1], m[5], m[9]]);
        radius / distance.max(0.01) * focal * self.size[1] * 0.5
    }
    /// The middle and the radius of the outline of a sphere, in logical
    /// pixels, and how far away its center is.
    ///
    /// The outline is not where the sphere is widest, but where lines from the
    /// eye touch it. From close by it is much larger than the radius divided by
    /// the distance, and beside the line of sight its middle lies farther out
    /// than the center of the sphere.
    pub fn outline(&self, center: Vec3, radius: f32) -> Option<([f32; 2], f32, f32)> {
        let camera = &self.camera;
        let way = sub(center, camera.eye);
        let [x, y, ahead] = [dot(way, camera.right), dot(way, camera.up), -dot(way, camera.back)];
        if ahead <= 0.05 {
            return None;
        }
        let aside = (x * x + y * y).sqrt();
        let angle = aside.atan2(ahead);
        let half = (radius / length(way)).min(0.98).asin();
        // Beyond this, the edge is nearly beside the eye.
        let [near, far] = [angle - half, angle + half].map(|a| a.clamp(-1.5, 1.5).tan());
        let middle = (near + far) * 0.5 / aside.max(1e-6);
        let along = add(scale(camera.right, x * middle), scale(camera.up, y * middle));
        let (point, _) = self.project(add(camera.eye, sub(along, camera.back)))?;
        Some((point, self.pixels((far - near) * 0.5, 1.0), ahead))
    }
}

pub fn blast(nova: f32) -> f32 {
    ((nova - BLAST) / (1.0 - BLAST)).clamp(0.0, 1.0)
}
fn wave_radius(blast: f32) -> f32 {
    blast.powf(0.62) * 92.0
}
/// A point on a smooth curve that begins toward `b` and ends coming from `c`.
pub fn curve(a: Vec3, b: Vec3, c: Vec3, d: Vec3, t: f32) -> Vec3 {
    let u = 1.0 - t;
    let part = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    std::array::from_fn(|i| a[i] * part[0] + b[i] * part[1] + c[i] * part[2] + d[i] * part[3])
}

/// How much of the blast has gone over a body, from 0 to 1.
pub fn damage(body: BodyId, nova: f32) -> f32 {
    if body == SUN || nova <= BLAST {
        return 0.0;
    }
    smoothstep(0.0, 26.0, wave_radius(blast(nova)) - BODIES[body].orbit)
}

pub fn azimuth(body: BodyId, days: f64) -> f32 {
    let planet = &BODIES[body];
    ((days * f64::from(planet.orbit_rate())) % f64::from(TAU)) as f32 + planet.start
}

fn orbit_point(body: BodyId, angle: f32) -> Vec3 {
    let planet = &BODIES[body];
    [
        planet.orbit * angle.cos(),
        planet.orbit * planet.incline * (angle + 1.0).sin(),
        planet.orbit * angle.sin(),
    ]
}

pub fn position(body: BodyId, days: f64, nova: f32) -> Vec3 {
    let hit = damage(body, nova);
    let p = orbit_point(body, azimuth(body, days));
    // The blast throws planets outward and out of their common plane.
    let lift = (body as f32 * 2.4).sin() * 9.0 * hit;
    add(scale(p, 1.0 + 0.75 * hit), [0.0, lift, 0.0])
}

pub fn radius(body: BodyId, nova: f32) -> f32 {
    let r = BODIES[body].radius;
    if body != SUN {
        return r * (1.0 - 0.35 * damage(body, nova));
    }
    let collapsed = 1.0 - 0.80 * smoothstep(0.02, BLAST, nova);
    let rebound = 1.0 + 1.1 * (-((nova - BLAST - 0.015) / 0.02).powi(2)).exp();
    r * collapsed * rebound
}

fn spin(body: BodyId, days: f64, seconds: f32) -> f32 {
    // A real day would be a blur at the speed of the calendar.
    let hours = BODIES[body].day_hours.clamp(9.0, 900.0);
    seconds * 0.9 / hours.sqrt() + (days * 0.02 % f64::from(TAU)) as f32
}

pub struct Scene {
    pub textures: Textures,
    sphere: Arc<SgfxMesh>,
    shade: Arc<SgfxMesh>,
    quad: Arc<SgfxMesh>,
    lit_quad: Arc<SgfxMesh>,
    rings: Arc<SgfxMesh>,
    disc: Arc<SgfxMesh>,
    stars: [Arc<SgfxMesh>; 3],
    rocks: Vec<Rock>,
    solid: SgfxMeshHandle,
    dust: SgfxMeshHandle,
    streaks: Vec<([f32; 2], f32, [f32; 3])>,
    debris: Vec<(Vec3, f32, f32)>,
    lines: SgfxMeshHandle,
    near_lines: SgfxMeshHandle,
    day: SgfxMeshHandle,
    clouds: SgfxMeshHandle,
    sparks: SgfxMeshHandle,
    revision: u64,
    pub triangles: usize,
    pub draws: usize,
}

type Vertices = Vec<SgfxCanvasVertex>;

fn vertex([x, y, z]: Vec3, color: [f32; 4], uv: [f32; 2]) -> SgfxCanvasVertex {
    SgfxCanvasVertex::new([x, y, z, 1.0], color).with_tex_coord(uv)
}
fn face(out: &mut Vertices, [a, b, c, d]: [SgfxCanvasVertex; 4]) {
    out.extend([a, b, c, a, c, d]);
}
fn white(alpha: f32) -> [f32; 4] {
    [1.0, 1.0, 1.0, alpha]
}
fn tint([r, g, b]: [f32; 3], alpha: f32) -> Color {
    Color::rgba_f32(
        r.clamp(0.0, 1.0),
        g.clamp(0.0, 1.0),
        b.clamp(0.0, 1.0),
        alpha.clamp(0.0, 1.0),
    )
}

/// How bright the ground is where the Sun stands at this height, which is the
/// sine of the angle above the horizon.
fn daylight(height: f32) -> f32 {
    ((height + 0.10) / 1.10).max(0.0).powf(0.55)
}

/// The colors of a sphere in the light of the Sun, which is low and red along
/// the border of the night. The night itself is clear.
fn sunlit(sun: Vec3) -> Vertices {
    sphere(|p| {
        let height = dot(p, sun);
        let l = daylight(height);
        let high = smoothstep(-0.05, 0.38, height);
        [l, l * lerp(0.78, 1.0, high), l * lerp(0.60, 1.0, high), smoothstep(-0.12, 0.08, height)]
    })
}

/// A unit sphere whose vertex colors come from the direction.
fn sphere(color: impl Fn(Vec3) -> [f32; 4]) -> Vertices {
    let corners: Vec<_> = (0..=ROWS)
        .flat_map(|row| (0..=COLUMNS).map(move |column| (column, row)))
        .map(|(column, row)| {
            let uv = [column as f32 / COLUMNS as f32, row as f32 / ROWS as f32];
            let p = direction(uv[0], uv[1]);
            vertex(p, color(p), uv)
        })
        .collect();
    let mut out = Vec::with_capacity(COLUMNS * ROWS * 6);
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let i = row * (COLUMNS + 1) + column;
            let below = i + COLUMNS + 1;
            face(
                &mut out,
                [corners[i], corners[i + 1], corners[below + 1], corners[below]],
            );
        }
    }
    out
}

/// A square from -1 to 1 whose opacity depends on x.
fn quad(cells: usize, alpha: impl Fn(f32) -> f32) -> Arc<SgfxMesh> {
    let mut out = Vec::new();
    let corner = |column: usize, row: usize| {
        let [u, v] = [column, row].map(|i| i as f32 / cells as f32);
        let x = u * 2.0 - 1.0;
        vertex([x, v * 2.0 - 1.0, 0.0], white(alpha(x)), [u, v])
    };
    for i in 0..cells * cells {
        let (x, y) = (i % cells, i / cells);
        face(
            &mut out,
            [corner(x, y), corner(x + 1, y), corner(x + 1, y + 1), corner(x, y + 1)],
        );
    }
    SgfxMesh::new(out)
}

/// The rings, in the unit of the planet, with its shadow toward -x.
fn ring_mesh() -> Arc<SgfxMesh> {
    let (turns, bands) = (180, 14);
    let corner = |turn: usize, band: usize| {
        let (s, c) = (turn as f32 / turns as f32 * TAU).sin_cos();
        let t = band as f32 / bands as f32;
        let r = lerp(RING_INNER, RING_OUTER, t);
        let shadow = if c < 0.0 { 1.0 - smoothstep(0.86, 1.04, (r * s).abs()) } else { 0.0 };
        let light = 1.0 - 0.93 * shadow;
        vertex([r * c, 0.0, r * s], [light, light, light, 1.0], [t, 0.5])
    };
    let mut out = Vec::new();
    for turn in 0..turns {
        for band in 0..bands {
            face(
                &mut out,
                [
                    corner(turn, band),
                    corner(turn + 1, band),
                    corner(turn + 1, band + 1),
                    corner(turn, band + 1),
                ],
            );
        }
    }
    SgfxMesh::new(out)
}

fn stars(seed: u32, count: usize) -> Arc<SgfxMesh> {
    const TINTS: [[f32; 3]; 5] = [
        [1.0, 1.0, 1.0],
        [0.72, 0.82, 1.0],
        [1.0, 0.88, 0.72],
        [1.0, 0.74, 0.66],
        [0.86, 0.90, 1.0],
    ];
    let mut random = Random(seed);
    let mut out = Vec::new();
    for _ in 0..count {
        let p = random.direction();
        let right = normalize([p[2], 0.0, -p[0]]);
        let up = [
            p[1] * right[2] - p[2] * right[1],
            p[2] * right[0] - p[0] * right[2],
            p[0] * right[1] - p[1] * right[0],
        ];
        let magnitude = random.next().powi(7);
        let size = 0.0017 + 0.0052 * magnitude;
        let [r, g, b] = TINTS[(random.next() * 5.0) as usize % 5];
        let color = [r, g, b, (0.35 + 0.35 * random.next() + magnitude).min(1.0)];
        let corner = |x: f32, y: f32| {
            let at = add(p, add(scale(right, x * size), scale(up, y * size)));
            vertex(at, color, [x * 0.5 + 0.5, y * 0.5 + 0.5])
        };
        face(&mut out, [corner(-1., -1.), corner(1., -1.), corner(1., 1.), corner(-1., 1.)]);
    }
    SgfxMesh::new(out)
}

/// One of the rocks between Mars and Jupiter.
struct Rock {
    belt: usize,
    center: Vec3,
    size: f32,
    corners: [Vec3; 4],
    /// Colors of its sides, lit from the center of the system.
    sides: [[f32; 4]; 4],
}

const SIDES: [[usize; 3]; 4] = [[0, 1, 2], [0, 2, 3], [0, 3, 1], [1, 3, 2]];

fn rocks(seed: u32, count: usize) -> Vec<Rock> {
    let mut random = Random(seed);
    (0..count)
        .map(|i| {
            let angle = random.next() * TAU;
            let spread = random.next() + random.next() - 1.0;
            let r = 19.0 + spread * 2.2;
            let y = (random.next() + random.next() - 1.0) * 0.75;
            let center = [r * angle.cos(), y, r * angle.sin()];
            let size = 0.018 + 0.075 * random.next().powi(5);
            let tone = random.between(0.45, 1.0);
            let corners: [Vec3; 4] = std::array::from_fn(|_| scale(random.direction(), size));
            let sides = SIDES.map(|[i, j, k]| {
                let middle = add(add(corners[i], corners[j]), corners[k]);
                let lit = dot(normalize(middle), scale(normalize(center), -1.0));
                let light = tone * (0.10 + 0.9 * smoothstep(-0.3, 1.0, lit));
                [light, light * 0.90, light * 0.78, 1.0]
            });
            Rock { belt: i % 3, center, size, corners, sides }
        })
        .collect()
}

impl Scene {
    pub fn new() -> Self {
        let mut random = Random(0x5ca1_ab1e);
        Self {
            textures: Textures::new(),
            sphere: SgfxMesh::new(sphere(|_| [1.0; 4])),
            shade: SgfxMesh::new(sphere(|p| {
                [0.0, 0.0, 0.004, 0.985 * (1.0 - daylight(p[0]))]
            })),
            quad: quad(1, |_| 1.0),
            lit_quad: quad(10, |x| 0.05 + 0.95 * smoothstep(-0.55, 0.6, x)),
            rings: ring_mesh(),
            disc: {
                let corner = |x: f32, z: f32| {
                    vertex([x, 0.0, z], white(1.0), [x * 0.5 + 0.5, z * 0.5 + 0.5])
                };
                let mut out = Vec::new();
                face(&mut out, [corner(-1., -1.), corner(1., -1.), corner(1., 1.), corner(-1., 1.)]);
                SgfxMesh::new(out)
            },
            stars: [stars(11, 1500), stars(23, 900), stars(37, 900)],
            rocks: rocks(5, 3400),
            solid: SgfxMeshHandle::new(),
            dust: SgfxMeshHandle::new(),
            streaks: (0..420)
                .map(|i| {
                    let angle = random.next() * TAU;
                    let r = random.between(0.5, 7.0);
                    let color = [[0.65, 0.80, 1.0], [1.0, 1.0, 1.0], [1.0, 0.55, 0.50]][i % 3];
                    ([r * angle.cos(), r * angle.sin()], random.next(), color)
                })
                .collect(),
            debris: (0..1100)
                .map(|_| (random.direction(), random.between(0.18, 1.0).sqrt(), random.next()))
                .collect(),
            lines: SgfxMeshHandle::new(),
            near_lines: SgfxMeshHandle::new(),
            day: SgfxMeshHandle::new(),
            clouds: SgfxMeshHandle::new(),
            sparks: SgfxMeshHandle::new(),
            revision: 0,
            triangles: 0,
            draws: 0,
        }
    }

    pub fn frame(&mut self, shot: &Shot) -> Arc<SgfxCanvasFrame> {
        self.revision += 1;
        let revision = self.revision;
        let textures = &self.textures;
        let camera = &shot.camera;
        let mut draws: Vec<SgfxCanvasDraw> = Vec::new();
        let mut triangles = 0;
        let mut put = |mesh: &Arc<SgfxMesh>, m: Mat4, texture: Option<&Arc<SgfxTexture>>, color: Color| {
            if color.a <= 0.002 {
                return;
            }
            triangles += mesh.triangle_count();
            let draw = SgfxCanvasDraw::new(Arc::clone(mesh), m).tint(color);
            draws.push(match texture {
                Some(texture) => draw.texture(Arc::clone(texture)),
                None => draw,
            });
        };
        let world = |m: Mat4| mul(camera.view_projection, m);
        // A square that faces the eye, with its x axis turned by an angle.
        let facing = |at: Vec3, w: f32, h: f32, angle: f32| {
            let (s, c) = angle.sin_cos();
            let x = add(scale(camera.right, c * w), scale(camera.up, s * w));
            let y = add(scale(camera.right, -s * h), scale(camera.up, c * h));
            basis(x, y, scale(camera.back, 1.0), at)
        };

        let nova = shot.nova;
        let blast = shot.blast();
        let sky = |m: Mat4, depth: f32| at_depth(mul(camera.sky_projection, m), depth);
        let stretch = 1.0 - 0.3 * shot.warp;
        put(&self.sphere, sky(IDENTITY, 0.999_99), Some(&textures.sky), tint([stretch; 3], 1.0));
        for (i, mesh) in self.stars.iter().enumerate() {
            let twinkle = 0.94 + 0.06 * (shot.seconds * (0.9 + 0.37 * i as f32) + i as f32 * 2.1).sin();
            put(mesh, sky(IDENTITY, 0.999_9 - i as f32 * 1e-5), Some(&textures.glow), tint([1.0; 3], twinkle * stretch));
        }

        // The light of the Sun lies behind everything, whatever its size.
        let sun = position(SUN, shot.days, nova);
        let sun_radius = radius(SUN, nova);
        let hot = smoothstep(0.05, BLAST, nova);
        let corona: [f32; 3] = [1.0, lerp(0.55, 0.85, hot), lerp(0.22, 1.0, hot)];
        let pulse = 1.0 + 0.025 * (shot.seconds * 1.7).sin() + 0.015 * (shot.seconds * 2.9).sin();
        let glow = pulse * (1.0 + 1.6 * hot * (1.0 - blast));
        for (i, (size, alpha)) in [(7.4, 0.30), (3.0, 0.62), (1.75, 1.0)].into_iter().enumerate() {
            let size = BODIES[SUN].radius.min(sun_radius * 1.8) * size * glow;
            let m = at_depth(world(facing(sun, size, size, 0.0)), 0.9995 - i as f32 * 1e-5);
            let warm = [corona[0], corona[1] * (0.55 + 0.28 * i as f32), corona[2] * (0.7 + 0.4 * i as f32)];
            put(&self.quad, m, Some(&textures.glow), tint(warm, alpha));
        }

        // What is drawn first keeps its depth even where it is see-through. A
        // line in front of a body therefore comes after it, or it would cut it.
        let (far_lines, near_lines) = self.lines(shot);
        if !far_lines.is_empty() {
            put(&SgfxMesh::with_handle(self.lines, revision, far_lines), IDENTITY, None, Color::WHITE);
        }

        if shot.asteroids {
            let swept = smoothstep(0.0, 24.0, wave_radius(blast) - 19.0) * smoothstep(0.0, 0.01, blast);
            let (solid, dust) = self.belt(shot, 1.0 + 1.6 * swept);
            let left = tint([1.0; 3], 1.0 - swept);
            if !dust.is_empty() {
                put(&SgfxMesh::with_handle(self.dust, revision, dust), IDENTITY, Some(&textures.glow), left);
            }
            if !solid.is_empty() {
                put(&SgfxMesh::with_handle(self.solid, revision, solid), IDENTITY, None, left);
            }
        }

        // From far to near, since the air around a planet is see-through.
        let mut order: Vec<_> = (0..BODIES.len())
            .map(|body| {
                let at = position(body, shot.days, nova);
                (body, at, length(sub(at, camera.eye)))
            })
            .collect();
        order.sort_by(|a, b| b.2.total_cmp(&a.2));
        // The square on which the edge of a sphere glows, turned toward a light.
        let outline = |at: Vec3, r: f32, distance: f32, light: [f32; 2]| {
            // The outline of a sphere is seen from a little in front of its center.
            let sine = (r / distance).min(0.95);
            let front = distance - r * 1.03;
            let edge = front * sine / (1.0 - sine * sine).sqrt() / AIR_EDGE;
            let to_eye = normalize(sub(camera.eye, at));
            let mut m = facing(add(at, scale(to_eye, r * 1.03)), edge, edge, light[1].atan2(light[0]));
            // Square to the line of sight, not to the camera, or it is off near the border.
            if let Some(turned) = face_eye(to_eye, light, camera, edge) {
                m[..12].copy_from_slice(&turned[..12]);
            }
            world(m)
        };
        for (body, at, distance) in order {
            let r = radius(body, nova);
            let turn = spin(body, shot.days, shot.seconds);
            let seen = shot.pixels(r, distance);
            let hit = damage(body, nova);
            let tumble = rotation_x(hit * 2.6 * (body as f32).sin());
            let place = translation(at);
            let globe = |size: f32, turn: f32| {
                let axis = mul(rotation_z(BODIES[body].tilt), tumble);
                world(mul(place, mul(axis, mul(rotation_y(turn), scaling(r * size)))))
            };
            if body == SUN {
                let white: [f32; 3] = [1.0, lerp(1.0, 0.98, hot), 1.0];
                put(&self.sphere, globe(1.0, turn), Some(textures.bodies[SUN].at(seen)), tint(white, 1.0));
                put(&self.sphere, globe(1.012, -turn * 1.7), Some(textures.flames.at(seen)), tint([1.0; 3], 1.0));
                // Matter this hot has no color left.
                put(&self.sphere, globe(1.02, 0.0), None, tint([0.93, 0.96, 1.0], hot * 0.92));
                put(&self.quad, outline(at, r * 1.02, distance, [1.0, 0.0]), Some(&textures.air), tint([1.0, lerp(0.66, 0.95, hot), lerp(0.30, 1.0, hot)], 1.0));
                continue;
            }
            let to_sun = normalize(sub(sun, at));
            let toward = rotation_y((-to_sun[2]).atan2(to_sun[0]));
            let shade = |size: f32| world(mul(place, mul(toward, scaling(r * size))));
            let burnt = 1.0 - 0.72 * hit;
            let ember = tint([burnt, burnt * (1.0 - 0.45 * hit), burnt * (1.0 - 0.6 * hit)], 1.0);
            let close = distance < r * 16.0;
            if body == EARTH && close {
                // Lights shine only where the day does not cover them.
                let sun_over = |turn: f32| -> Vec3 {
                    let axis = mul(rotation_z(BODIES[body].tilt), mul(tumble, rotation_y(turn)));
                    std::array::from_fn(|i| dot([axis[i * 4], axis[i * 4 + 1], axis[i * 4 + 2]], to_sun))
                };
                put(&self.sphere, globe(1.0, turn), Some(textures.night.at(seen)), ember);
                let day = SgfxMesh::with_handle(self.day, revision, sunlit(sun_over(turn)));
                put(&day, globe(1.003, turn), Some(textures.bodies[EARTH].at(seen)), ember);
                let drift = turn * 1.18 + 0.7;
                let clouds = SgfxMesh::with_handle(self.clouds, revision, sunlit(sun_over(drift)));
                put(&clouds, globe(1.014, drift), Some(textures.clouds.at(seen)), tint([1.0; 3], 1.0 - hit));
            } else {
                put(&self.sphere, globe(1.0, turn), Some(textures.bodies[body].at(seen)), ember);
                if body == EARTH {
                    put(&self.sphere, globe(1.014, turn * 1.18 + 0.7), Some(textures.clouds.at(seen)), tint([1.0; 3], 1.0 - hit));
                }
                put(&self.shade, shade(if body == EARTH { 1.018 } else { 1.008 }), None, Color::WHITE);
            }
            if body == SATURN {
                let axis = rotation_z(BODIES[body].tilt);
                // The shadow falls away from the Sun, measured in the plane of the rings.
                let flat = |i: usize| dot([axis[i * 4], axis[i * 4 + 1], axis[i * 4 + 2]], to_sun);
                let angle = (-flat(2)).atan2(flat(0));
                let m = mul(place, mul(mul(axis, tumble), mul(rotation_y(angle), scaling(r))));
                put(&self.rings, world(m), Some(&textures.rings), tint([1.0; 3], 1.0 - 0.9 * hit));
            }
            let light = [dot(to_sun, camera.right), dot(to_sun, camera.up)];
            let strength = match body {
                1 => 0.16,
                4 => 0.50,
                EARTH => 1.0,
                _ => 0.72,
            };
            let color = std::array::from_fn(|i| lerp(BODIES[body].accent[i], 1.0, 0.12));
            // With the Sun behind the eye or behind the body, all of the edge glows.
            let around = smoothstep(0.50, 0.97, dot(to_sun, normalize(sub(camera.eye, at))).abs());
            let strength = strength * (1.0 - hit);
            // One lies a little in front of the other, or depth would cut them apart.
            for (mesh, size, part) in [(&self.lit_quad, 1.0, 1.0 - around), (&self.quad, 1.003, 0.6 * around)] {
                put(mesh, outline(at, r * size, distance, light), Some(&textures.air), tint(color, strength * part));
            }

            let moons: &[(f32, f32, f32)] = match body {
                EARTH => &[(2.5, 0.27, 0.23)],
                JUPITER => &[(1.55, 0.05, 0.62), (1.85, 0.045, 0.44), (2.3, 0.07, 0.29), (2.9, 0.06, 0.18)],
                SATURN => &[(2.9, 0.06, 0.25)],
                _ => &[],
            };
            for (i, &(orbit, size, rate)) in moons.iter().enumerate() {
                let a = shot.seconds * rate + i as f32 * 1.9 + 0.6;
                let moon = add(at, scale([a.cos(), 0.14 * (a + 0.5).sin(), a.sin()], orbit * r));
                // On the far side of the planet, depth sorts it out.
                let m = mul(translation(moon), mul(rotation_y(a), scaling(r * size)));
                put(&self.sphere, world(m), Some(textures.moon.at(seen * size)), ember);
                let m = mul(translation(moon), mul(toward, scaling(r * size * 1.02)));
                put(&self.shade, world(m), None, Color::WHITE);
            }
        }

        if !near_lines.is_empty() {
            put(&SgfxMesh::with_handle(self.near_lines, revision, near_lines), IDENTITY, None, Color::WHITE);
        }

        // Light that the lens spreads over whatever is in front of the Sun.
        let seen = shot.project(sun).filter(|(p, _)| {
            (-0.3..1.3).contains(&(p[0] / shot.size[0])) && (-0.3..1.3).contains(&(p[1] / shot.size[1]))
        });
        if let Some((center, distance)) = seen {
            let clear = self.sunlight(shot, center, distance);
            let size = distance * 0.42 * (1.0 + 0.8 * hot);
            let over = at_depth(world(facing(sun, size, size, 0.0)), 0.0004);
            put(&self.quad, over, Some(&textures.glow), tint(corona, 0.34 * clear));
            // Ghosts on the line from the Sun through the middle of the picture.
            let aspect = shot.size[0] / shot.size[1];
            let [x, y] = [center[0] / shot.size[0] * 2.0 - 1.0, 1.0 - center[1] / shot.size[1] * 2.0];
            let away = smoothstep(0.12, 0.7, (x * x + y * y).sqrt());
            for (along, size, color, alpha) in [
                (0.45, 0.05, [1.0, 0.55, 0.35], 0.16),
                (-0.25, 0.10, [0.45, 0.75, 1.0], 0.10),
                (-0.55, 0.045, [0.65, 1.0, 0.80], 0.15),
                (-1.05, 0.19, [1.0, 0.45, 0.55], 0.08),
            ] {
                let m = basis([size / aspect, 0., 0.], [0., size, 0.], [0., 0., 1.], [x * along, y * along, 0.0002]);
                put(&self.quad, m, Some(&textures.flare), tint(color, alpha * clear * away));
            }
        }

        if blast > 0.0 {
            let front = wave_radius(blast);
            let fade = (1.0 - blast).powf(0.8);
            put(&self.disc, world(scaling(front / 0.93)), Some(&textures.wave), tint([1.0, 0.62, 0.42], fade));
            let ball = facing(sun, front * 0.55, front * 0.55, shot.seconds * 0.1);
            put(&self.quad, at_depth(world(ball), 0.0003), Some(&textures.glow), tint([1.0, 0.35, 0.30], 0.55 * fade));
            put(
                &self.quad,
                at_depth(world(facing(sun, front / 0.93 * 0.8, front / 0.93 * 0.8, 0.0)), 0.0002),
                Some(&textures.wave),
                tint([0.70, 0.80, 1.0], 0.55 * fade),
            );
        }
        let sparks = self.sparks(shot);
        if !sparks.is_empty() {
            put(&SgfxMesh::with_handle(self.sparks, revision, sparks), IDENTITY, None, Color::WHITE);
        }

        self.triangles = triangles;
        self.draws = draws.len();
        let mut frame = SgfxCanvasFrame::new(revision, Color::BLACK)
            .depth_tested()
            .reference_aspect(shot.size[0] / shot.size[1]);
        for draw in draws {
            frame = frame.draw(draw);
        }
        Arc::new(frame)
    }

    /// Near rocks as solids, and those smaller than a pixel as soft points. Bare
    /// triangles of that size would blink as they pass between the pixels.
    fn belt(&self, shot: &Shot, spread: f32) -> (Vertices, Vertices) {
        let (mut solid, mut dust) = (Vec::new(), Vec::new());
        let turns: [Mat4; 3] = std::array::from_fn(|i| {
            let turn = (shot.days * (0.0032 + 0.0007 * i as f64) % f64::from(TAU)) as f32;
            mul(shot.camera.view_projection, mul(rotation_y(turn), scaling(spread)))
        });
        for rock in &self.rocks {
            let m = &turns[rock.belt];
            let clip = transform(m, rock.center);
            let w = clip[3];
            if w < 0.05 || clip[0].abs() > w * 1.1 || clip[1].abs() > w * 1.1 {
                continue;
            }
            let pixels = shot.pixels(rock.size, w);
            if pixels > 3.0 {
                for (side, color) in SIDES.iter().zip(rock.sides) {
                    for corner in side {
                        let at = transform(m, add(rock.center, rock.corners[*corner]));
                        solid.push(SgfxCanvasVertex::new(at, color));
                    }
                }
                continue;
            }
            // Behind all planets, or the empty corners of a point would cover them.
            let half = pixels.max(0.8) * 3.0;
            let (x, y) = (half / shot.size[0] * 2.0 * w, half / shot.size[1] * 2.0 * w);
            let [r, g, b, _] = rock.sides[0];
            let light = 0.45 + 0.55 * r;
            let color = [light, light * g / r, light * b / r, (0.25 + 0.55 * pixels).min(1.0)];
            let corner = |u: f32, v: f32| {
                let at = [clip[0] + x * (u * 2.0 - 1.0), clip[1] + y * (v * 2.0 - 1.0), w * 0.9993, w];
                SgfxCanvasVertex::new(at, color).with_tex_coord([u, v])
            };
            face(&mut dust, [corner(0., 0.), corner(1., 0.), corner(1., 1.), corner(0., 1.)]);
        }
        (solid, dust)
    }

    /// How much of the Sun is not behind a planet.
    fn sunlight(&self, shot: &Shot, center: [f32; 2], distance: f32) -> f32 {
        let mut clear = 1.0f32;
        for body in 1..BODIES.len() {
            if let Some((p, d)) = shot.project(position(body, shot.days, shot.nova))
                && d < distance
            {
                let r = shot.pixels(BODIES[body].radius, d);
                let off = ((p[0] - center[0]).powi(2) + (p[1] - center[1]).powi(2)).sqrt();
                let sun = shot.pixels(radius(SUN, shot.nova), distance);
                let covered = 1.0 - smoothstep((r - sun).max(0.0), r + sun, off);
                clear = clear.min(1.0 - covered * (r / sun).min(1.0).powi(2));
            }
        }
        clear
    }

    /// Orbits as ribbons with the same width everywhere on the screen. The
    /// second part of them passes in front of a body.
    fn lines(&self, shot: &Shot) -> (Vertices, Vertices) {
        let mut out = (Vec::new(), Vec::new());
        let visible = 1.0 - smoothstep(0.0, 0.10, shot.blast());
        if visible <= 0.0 {
            return out;
        }
        let discs: Vec<_> = (0..BODIES.len())
            .filter_map(|body| {
                let (p, distance) = shot.project(position(body, shot.days, shot.nova))?;
                Some((body, p, distance, shot.pixels(radius(body, shot.nova), distance) + 3.0))
            })
            .collect();
        // The orbit of a body itself ends inside of it.
        let covers = |own: BodyId, a: Vec3, b: Vec3| {
            (0..=4).any(|i| {
                let t = i as f32 / 4.0;
                let at = std::array::from_fn(|k| lerp(a[k], b[k], t));
                shot.project(at).is_some_and(|(p, near)| {
                    discs.iter().any(|(body, center, distance, r)| {
                        *body != own
                            && near < *distance && (p[0] - center[0]).hypot(p[1] - center[1]) < *r
                    })
                })
            })
        };
        // Close to a body, only the lines that lead there or away from it.
        let far = shot.focus.map_or(1.0, |body| {
            let away = length(sub(position(body, shot.days, shot.nova), shot.camera.eye));
            smoothstep(9.0, 26.0, away / radius(body, shot.nova))
        });
        for pair in shot.route.windows(2) {
            let part = if shot.focus.is_some_and(|body| pair.contains(&body)) { 1.0 } else { far };
            if part <= 0.0 {
                continue;
            }
            const STEPS: usize = 72;
            let [a, b] = [pair[0], pair[1]].map(|body| position(body, shot.days, shot.nova));
            let way = sub(b, a);
            let rise = [0.0, length(way) * 0.22, 0.0];
            let (first, second) = (add(add(a, scale(way, 0.25)), rise), add(add(a, scale(way, 0.75)), rise));
            let mut previous: Option<([f32; 4], [f32; 4])> = None;
            for step in 0..=STEPS {
                let t = step as f32 / STEPS as f32;
                let point = curve(a, first, second, b, t);
                let clip = transform(&shot.camera.view_projection, point);
                if clip[3] < 0.05 {
                    previous = None;
                    continue;
                }
                // Light runs along the line in the direction of travel.
                let wave = (0.5 + 0.5 * ((t * length(way) * 0.35 - shot.seconds * 1.1) * TAU).sin()).powi(3);
                let clear = smoothstep(1.0, 6.0, length(sub(point, shot.camera.eye)));
                let color = [1.0, lerp(0.38, 0.86, wave), lerp(0.36, 0.80, wave), (0.42 + 0.58 * wave) * visible * clear * part];
                if let Some((from, from_color)) = previous {
                    ribbon(&mut out.1, shot.size, (from, from_color), (clip, color), 2.3);
                }
                previous = Some((clip, color));
            }
        }
        if !shot.orbits {
            return out;
        }
        for body in 1..BODIES.len() {
            const STEPS: usize = 160;
            let now = azimuth(body, shot.days);
            let accent = BODIES[body].accent;
            let selected = shot.focus == Some(body);
            let mut previous: Option<([f32; 4], [f32; 4], Vec3)> = None;
            for step in 0..=STEPS {
                let behind = step as f32 / STEPS as f32;
                let point = orbit_point(body, now - behind * TAU);
                // Bright just behind the planet, like the tail of a comet.
                let tail = (1.0 - behind).powi(3);
                let near = length(sub(point, shot.camera.eye));
                let clear = smoothstep(0.6, 5.0, near) * smoothstep(1.0, 3.2, near / BODIES[body].radius);
                let alpha = (0.13 + 0.62 * tail + if selected { 0.18 } else { 0.0 }) * visible * clear;
                let clip = transform(&shot.camera.view_projection, point);
                let color = [
                    lerp(accent[0], 1.0, 0.15),
                    lerp(accent[1], 1.0, 0.15),
                    lerp(accent[2], 1.0, 0.15),
                    alpha,
                ];
                if clip[3] < 0.05 {
                    previous = None;
                    continue;
                }
                if let Some((mut from, from_color, from_point)) = previous {
                    let width = if selected { 2.0 } else { 1.35 };
                    let mut to = clip;
                    let part = if covers(body, from_point, point) {
                        &mut out.1
                    } else {
                        from[2] = from[3] * 0.9994;
                        to[2] = to[3] * 0.9994;
                        &mut out.0
                    };
                    ribbon(part, shot.size, (from, from_color), (to, color), width);
                }
                previous = Some((clip, color, point));
            }
        }
        out
    }

    /// Stars that rush past during a jump, and what is left of the Sun.
    fn sparks(&self, shot: &Shot) -> Vertices {
        let mut out = Vec::new();
        if shot.warp > 0.01 {
            const DEPTH: f32 = 46.0;
            for &([x, y], start, color) in &self.streaks {
                let z = DEPTH - (start * DEPTH + shot.seconds * (6.0 + 74.0 * shot.warp)) % DEPTH;
                let long = 0.15 + 15.0 * shot.warp * shot.warp;
                let place = |z: f32| {
                    let mut clip = transform(
                        &shot.camera.sky_projection,
                        add(
                            add(scale(shot.camera.right, x), scale(shot.camera.up, y)),
                            scale(shot.camera.back, -z),
                        ),
                    );
                    clip[2] = clip[3] * 0.000_05;
                    clip
                };
                let near = z.max(0.4);
                let alpha = 0.8 * shot.warp * smoothstep(0.0, 0.25, 1.0 - z / DEPTH);
                let with = |a: f32| [color[0], color[1], color[2], a];
                ribbon(&mut out, shot.size, (place(near), with(alpha)), (place(near + long), with(0.0)), 2.4);
            }
        }
        let blast = shot.blast();
        if blast > 0.0 && blast < 1.0 {
            for &(way, speed, phase) in &self.debris {
                let travel = wave_radius(blast) * speed;
                let place = |r: f32| {
                    let mut clip = transform(&shot.camera.view_projection, scale(way, r));
                    // In front of the glow, which would hide it.
                    clip[2] = clip[3] * 0.000_05;
                    clip
                };
                let (head, tail) = (place(travel), place(travel * (0.955 - 0.03 * phase)));
                if head[3] < 0.1 || tail[3] < 0.1 {
                    continue;
                }
                let flicker = 0.65 + 0.35 * (shot.seconds * 9.0 + phase * 40.0).sin();
                let cool = smoothstep(0.0, 0.75, blast + phase * 0.25);
                let color = [1.0, lerp(0.92, 0.26, cool), lerp(0.80, 0.20, cool)];
                let alpha = (1.0 - blast).powf(0.7) * flicker;
                let with = |a: f32| [color[0], color[1], color[2], a];
                ribbon(&mut out, shot.size, (head, with(alpha)), (tail, with(0.0)), 2.0 + 1.6 * phase);
            }
        }
        out
    }
}

/// The axes of a square whose normal is the line of sight to its center.
fn face_eye(to_eye: Vec3, light: [f32; 2], camera: &Camera, size: f32) -> Option<Mat4> {
    let wanted = add(scale(camera.right, light[0]), scale(camera.up, light[1]));
    let x = sub(wanted, scale(to_eye, dot(wanted, to_eye)));
    if length(x) < 1e-3 {
        return None;
    }
    let x = normalize(x);
    let y = crate::math::cross(to_eye, x);
    Some(basis(scale(x, size), scale(y, size), to_eye, [0.0; 3]))
}

/// A line in clip space, `width` logical pixels wide with soft sides.
fn ribbon(
    out: &mut Vertices,
    size: [f32; 2],
    (a, a_color): ([f32; 4], [f32; 4]),
    (b, b_color): ([f32; 4], [f32; 4]),
    width: f32,
) {
    if a_color[3] < 0.004 && b_color[3] < 0.004 {
        return;
    }
    let screen = |p: [f32; 4]| [p[0] / p[3] * size[0] * 0.5, p[1] / p[3] * size[1] * 0.5];
    let (from, to) = (screen(a), screen(b));
    if [from, to].iter().all(|p| p[0].abs() > size[0] * 1.5 || p[1].abs() > size[1] * 1.5) {
        return;
    }
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let long = (dx * dx + dy * dy).sqrt().max(1e-4);
    let side = [-dy / long * width / size[0] * 2.0, dx / long * width / size[1] * 2.0];
    let corner = |p: [f32; 4], color: [f32; 4], s: f32| {
        let alpha = if s == 0.0 { color[3] } else { 0.0 };
        SgfxCanvasVertex::new(
            [p[0] + side[0] * s * p[3], p[1] + side[1] * s * p[3], p[2], p[3]],
            [color[0], color[1], color[2], alpha],
        )
    };
    for s in [-1.0, 1.0] {
        face(
            out,
            [corner(a, a_color, 0.0), corner(b, b_color, 0.0), corner(b, b_color, s), corner(a, a_color, s)],
        );
    }
}

/// The angle at which a camera sees a planet with the Sun over its shoulder.
pub const SUNNY_SIDE: f32 = PI - 1.02;
