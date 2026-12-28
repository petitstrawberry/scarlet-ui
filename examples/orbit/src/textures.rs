//! Every surface of the scene, computed when the application starts.

use crate::{
    catalog::{BODIES, SATURN, SUN},
    math::{Random, Vec3, lerp, normalize, smoothstep},
};
use scarlet_ui::{BitmapImage, Image, ImageSource, SgfxTexture};
use std::sync::Arc;

type Rgb = [f32; 3];

fn hash(x: i32, y: i32, z: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f);
    h = (h ^ (h >> 13)).wrapping_mul(0x5bd1_e995);
    ((h ^ (h >> 15)) & 0xffff) as f32 / 65_535.0
}

/// Smooth noise from 0 to 1. In three dimensions, it has no seam on a sphere.
fn noise(p: Vec3) -> f32 {
    let cell = p.map(|v| v.floor() as i32);
    let [x, y, z] = std::array::from_fn(|i| {
        let t = p[i] - cell[i] as f32;
        t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
    });
    let at = |dx, dy, dz| hash(cell[0] + dx, cell[1] + dy, cell[2] + dz);
    let row = |dy, dz| lerp(at(0, dy, dz), at(1, dy, dz), x);
    lerp(lerp(row(0, 0), row(1, 0), y), lerp(row(0, 1), row(1, 1), y), z)
}

fn fbm(p: Vec3, octaves: usize) -> f32 {
    let (mut p, mut sum, mut weight, mut total) = (p, 0.0, 0.5, 0.0);
    for _ in 0..octaves {
        sum += noise(p) * weight;
        total += weight;
        weight *= 0.5;
        // Turned a little, so that the grids of the octaves do not line up.
        p = [
            p[0] * 1.6 + p[2] * 1.2 + 17.3,
            p[1] * 2.0 + 9.1,
            p[2] * 1.6 - p[0] * 1.2 + 4.7,
        ];
    }
    sum / total
}

fn ridges(p: Vec3, octaves: usize) -> f32 {
    1.0 - (fbm(p, octaves) * 2.0 - 1.0).abs()
}
fn at(p: Vec3, s: f32) -> Vec3 {
    p.map(|v| v * s)
}
fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| lerp(a[i], b[i], t.clamp(0.0, 1.0)))
}
fn hex(value: u32) -> Rgb {
    [16, 8, 0].map(|shift| ((value >> shift) & 255) as f32 / 255.0)
}
/// A color of a gradient whose stops are evenly spaced.
fn gradient(stops: &[u32], t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
    let i = (t as usize).min(stops.len() - 2);
    mix(hex(stops[i]), hex(stops[i + 1]), t - i as f32)
}

/// Distance from the center of the nearest crater, measured in its radius.
fn crater(p: Vec3, density: f32) -> f32 {
    let q = at(p, density);
    let cell = q.map(|v| v.floor() as i32);
    let mut nearest = 9.0f32;
    for i in 0..27 {
        let c = [cell[0] + i % 3 - 1, cell[1] + i / 3 % 3 - 1, cell[2] + i / 9 - 1];
        let center = [
            c[0] as f32 + hash(c[0], c[1], c[2] + 91),
            c[1] as f32 + hash(c[0] + 47, c[1], c[2]),
            c[2] as f32 + hash(c[0], c[1] + 13, c[2]),
        ];
        let size = 0.12 + 0.38 * hash(c[0] + 5, c[1] + 7, c[2] + 11).powi(3);
        let d = [q[0] - center[0], q[1] - center[1], q[2] - center[2]];
        nearest = nearest.min((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() / size);
    }
    nearest
}
fn cratered(p: Vec3, base: Rgb, density: f32) -> Rgb {
    let d = crater(p, density);
    let floor = 1.0 - 0.32 * (1.0 - smoothstep(0.65, 0.95, d));
    let rim = 0.30 * smoothstep(0.75, 1.0, d) * (1.0 - smoothstep(1.0, 1.35, d));
    base.map(|v| v * (floor + rim))
}

/// The color of a body in a direction from its center.
fn surface(body: usize, p: Vec3) -> Rgb {
    let latitude = p[1];
    match body {
        SUN => {
            let cells = ridges(at(p, 9.0), 4);
            let large = fbm(at(p, 3.0), 4);
            let spots = smoothstep(0.66, 0.76, fbm(at(p, 4.3), 3));
            let heat = 0.30 + 0.55 * cells.powi(3) + 0.45 * (large - 0.4) - 0.7 * spots;
            gradient(&[0x8c1a04, 0xe2500a, 0xff8f1c, 0xffc95a, 0xfff3c4], heat)
        }
        1 => {
            let base = gradient(&[0x4e4742, 0x8d8078, 0xc4b5a6], fbm(at(p, 3.5), 5) * 1.5 - 0.25);
            cratered(p, cratered(p, base, 4.0), 9.0)
        }
        2 => {
            let warp = fbm(at(p, 2.0), 4);
            let q = [p[0] * 1.6 + warp, latitude * 5.0 + warp * 2.2, p[2] * 1.6 - warp];
            gradient(&[0xa8682a, 0xd9994c, 0xf2ca86, 0xfff0cc], fbm(q, 5) * 1.7 - 0.35)
        }
        3 => {
            let land = land(p);
            let ocean = gradient(&[0x04163c, 0x0a3a78, 0x1b74a8], smoothstep(-0.22, 0.0, land));
            let dry = smoothstep(0.42, 0.62, fbm(at(p, 3.1), 4) + 0.10 - (latitude.abs() - 0.36).abs() * 0.5);
            let ground = mix(hex(0x2c5a2a), hex(0xb59a5c), dry);
            let ground = mix(ground, hex(0x6d5a48), smoothstep(0.14, 0.3, land));
            let color = mix(ocean, ground, smoothstep(0.0, 0.012, land));
            let ice = smoothstep(0.80, 0.90, latitude.abs() + 0.16 * (fbm(at(p, 6.0), 4) - 0.5));
            mix(color, hex(0xf2f8ff), ice)
        }
        4 => {
            let base = gradient(
                &[0x54210f, 0x9c4520, 0xcf6d38, 0xeaa269],
                fbm(at(p, 2.4), 6) * 1.8 - 0.4,
            );
            let canyon = smoothstep(0.90, 0.985, ridges([p[0] * 2.0, latitude * 5.0, p[2] * 2.0], 4));
            let base = mix(cratered(p, base, 6.0), hex(0x3d160b), canyon * 0.55);
            let ice = smoothstep(0.88, 0.94, latitude.abs() + 0.10 * (fbm(at(p, 7.0), 4) - 0.5));
            mix(base, hex(0xfff4ea), ice)
        }
        5 => {
            let swirl = fbm([p[0] * 5.0, latitude * 13.0, p[2] * 5.0], 5) - 0.5;
            let bands = latitude * 8.5 + swirl * 1.35 + 0.25 * noise(at(p, 22.0));
            let tone = 0.5 + 0.5 * (bands * 1.9).sin() * (0.75 + 0.25 * (bands * 4.3).cos());
            let color = gradient(&[0x8a4f2c, 0xc98b5c, 0xeccba2, 0xfff4e0], tone);
            // The spot, as an ellipse on the southern hemisphere.
            let angle = p[2].atan2(p[0]) - 0.6;
            let spot = ((angle / 0.34).powi(2) + ((latitude + 0.36) / 0.115).powi(2)).sqrt();
            let rings = 0.5 + 0.5 * (spot * 9.0 + swirl * 5.0).sin();
            let red = mix(hex(0xb23c1e), hex(0xe58055), rings * 0.6);
            let color = mix(color, hex(0xfff0dc), 0.6 * (1.0 - smoothstep(1.0, 1.45, spot)));
            mix(color, red, 1.0 - smoothstep(0.82, 1.05, spot))
        }
        6 => {
            let swirl = fbm([p[0] * 2.0, latitude * 9.0, p[2] * 2.0], 4) - 0.5;
            let bands = latitude * 11.0 + swirl * 0.7;
            let tone = 0.55 + 0.32 * (bands * 1.7).sin() + 0.13 * (bands * 5.1).sin();
            gradient(&[0xa57f4e, 0xd8b479, 0xf2dba8, 0xfff3d2], tone)
        }
        7 => {
            let swirl = fbm([p[0], latitude * 5.0, p[2]], 4);
            gradient(&[0x5fb4c4, 0x92dde2, 0xc9f6f3], swirl * 0.7 + 0.35 * latitude.abs())
        }
        _ => {
            let swirl = fbm([p[0] * 2.2, latitude * 8.0, p[2] * 2.2], 5);
            let streak = smoothstep(0.66, 0.80, fbm([p[0] * 3.0, latitude * 22.0, p[2] * 3.0], 4));
            let color = gradient(&[0x16309a, 0x2f5fe0, 0x6fa0ff], swirl * 1.6 - 0.3);
            let angle = p[2].atan2(p[0]) - 1.1;
            let spot = ((angle / 0.26).powi(2) + ((latitude + 0.3) / 0.10).powi(2)).sqrt();
            let color = mix(color, hex(0x0e1f6e), 0.75 * (1.0 - smoothstep(0.6, 1.1, spot)));
            mix(color, hex(0xe6f0ff), streak * 0.75)
        }
    }
}

/// Height above the sea.
fn land(p: Vec3) -> f32 {
    let warp = fbm(at(p, 2.1), 3) - 0.5;
    let q = [p[0] * 1.55 + warp, p[1] * 1.55 + 3.4, p[2] * 1.55 - warp];
    fbm(q, 6) - 0.515
}

/// Call `pixel` with the direction that each texel of a world map shows.
fn map_texture(
    width: u32,
    height: u32,
    pixel: impl Fn(Vec3) -> [f32; 4] + Sync,
) -> Map {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let fill = |first: usize, rows: &mut [u8]| {
        for (i, texel) in rows.chunks_exact_mut(4).enumerate() {
            let i = first + i;
            let u = ((i as u32 % width) as f32 + 0.5) / width as f32;
            let v = ((i as u32 / width) as f32 + 0.5) / height as f32;
            texel.copy_from_slice(&bytes(pixel(direction(u, v))));
        }
    };
    let workers = workers();
    let band = (height as usize).div_ceil(workers) * width as usize;
    if workers == 1 {
        fill(0, &mut pixels);
    } else {
        std::thread::scope(|scope| {
            for (i, rows) in pixels.chunks_mut(band * 4).enumerate() {
                let fill = &fill;
                scope.spawn(move || fill(i * band, rows));
            }
        });
    }
    Map::new(width, height, pixels)
}

/// A world map in several sizes. The canvas samples only one texel at a time, so
/// a detailed map on a small planet would flicker with every step it turns.
pub struct Map(Vec<Arc<SgfxTexture>>);

impl Map {
    fn new(mut width: u32, mut height: u32, mut pixels: Vec<u8>) -> Self {
        let mut levels = Vec::new();
        while height > 16 {
            let (w, h) = (width / 2, height / 2);
            let half = (0..w * h * 4)
                .map(|i| {
                    let (x, y, channel) = (i / 4 % w * 2, i / 4 / w * 2, i % 4);
                    let texel = |x: u32, y: u32| u32::from(pixels[((y * width + x) * 4 + channel) as usize]);
                    ((texel(x, y) + texel(x + 1, y) + texel(x, y + 1) + texel(x + 1, y + 1) + 2) / 4) as u8
                })
                .collect();
            levels.push(SgfxTexture::rgba8(width, height, std::mem::replace(&mut pixels, half)));
            (width, height) = (w, h);
        }
        levels.push(SgfxTexture::rgba8(width, height, pixels));
        Self(levels)
    }

    /// The map for a sphere with this radius in logical pixels.
    pub fn at(&self, radius: f32) -> &Arc<SgfxTexture> {
        // The middle of the sphere shows this many texels for each pixel of a
        // display with two pixels per logical one.
        let width = 32 << (self.0.len() - 1);
        let texels = width as f32 / (std::f32::consts::TAU * radius.max(0.1) * 2.0);
        &self.0[(texels.log2().round().max(0.0) as usize).min(self.0.len() - 1)]
    }
}

/// Only the most detailed size.
fn single(mut map: Map) -> Arc<SgfxTexture> {
    map.0.swap_remove(0)
}

fn workers() -> usize {
    if cfg!(target_arch = "wasm32") {
        return 1;
    }
    std::thread::available_parallelism().map_or(1, |n| n.get().min(8))
}

/// The direction shown at a place of a world map. The meshes use it as well.
pub fn direction(u: f32, v: f32) -> Vec3 {
    let (sin, cos) = (u * std::f32::consts::TAU).sin_cos();
    let (r, y) = (v * std::f32::consts::PI).sin_cos();
    [r * cos, y, r * sin]
}

fn bytes(color: [f32; 4]) -> [u8; 4] {
    color.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
}
fn opaque([r, g, b]: Rgb) -> [f32; 4] {
    [r, g, b, 1.0]
}

/// A white square texture whose opacity depends on the distance to its center.
fn radial(size: u32, opacity: impl Fn(f32) -> f32) -> Arc<SgfxTexture> {
    let mut random = Random(77);
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for i in 0..size * size {
        let [x, y] = [i % size, i / size].map(|v| (v as f32 + 0.5) / size as f32 * 2.0 - 1.0);
        let value = opacity((x * x + y * y).sqrt()).clamp(0.0, 1.0);
        // Half a step of noise hides the steps of a wide, faint gradient.
        let noise = if value > 0.0 { random.next() - 0.5 } else { 0.0 };
        pixels.extend([255, 255, 255, (value * 255.0 + noise + 0.5).clamp(0.0, 255.0) as u8]);
    }
    SgfxTexture::rgba8(size, size, pixels)
}

/// The part of the quad of [`Textures::air`] that the body itself covers.
pub const AIR_EDGE: f32 = 0.74;

pub struct Textures {
    pub bodies: Vec<Map>,
    pub flames: Map,
    pub clouds: Map,
    pub night: Map,
    pub moon: Map,
    pub sky: Arc<SgfxTexture>,
    /// Across the rings of Saturn, from the inside out.
    pub rings: Arc<SgfxTexture>,
    pub glow: Arc<SgfxTexture>,
    pub air: Arc<SgfxTexture>,
    pub flare: Arc<SgfxTexture>,
    pub wave: Arc<SgfxTexture>,
}

impl Textures {
    pub fn new() -> Self {
        // Browsers compute these on the thread of the page.
        let width = if cfg!(target_arch = "wasm32") { 512 } else { 1024 };
        let height = width / 2;
        Self {
            bodies: (0..BODIES.len())
                .map(|body| map_texture(width, height, |p| opaque(surface(body, p))))
                .collect(),
            flames: map_texture(width / 2, height / 2, |p| {
                let v = ridges(at(p, 6.0), 4).powi(5);
                [1.0, 0.86, 0.5, v * 0.75]
            }),
            clouds: map_texture(width, height, |p| {
                let warp = fbm(at(p, 2.4), 4);
                let q = [p[0] * 2.4 + warp * 1.5, p[1] * 4.6, p[2] * 2.4 - warp * 1.5];
                [1.0, 1.0, 1.0, smoothstep(0.50, 0.72, fbm(q, 6)) * 0.92]
            }),
            night: map_texture(width, height, |p| {
                let ground = smoothstep(0.0, 0.02, land(p));
                let region = smoothstep(0.46, 0.62, fbm(at(p, 5.0), 3));
                let lights = smoothstep(0.62, 0.80, noise(at(p, 95.0))) * region * ground;
                let base = mix([0.006, 0.012, 0.03], [0.012, 0.014, 0.022], ground);
                opaque(mix(base, [1.0, 0.76, 0.38], lights * (1.0 - smoothstep(0.7, 0.8, p[1].abs()))))
            }),
            moon: map_texture(width / 2, height / 2, |p| {
                let base = gradient(&[0x57565a, 0x9b9a9c, 0xd8d6d2], fbm(at(p, 2.2), 5) * 1.6 - 0.3);
                opaque(cratered(p, cratered(p, base, 4.0), 8.0))
            }),
            sky: single(map_texture(width, height, |p| {
                // The Milky Way is a band around a tilted axis.
                let axis = normalize([0.42, 0.86, 0.28]);
                let off = p[0] * axis[0] + p[1] * axis[1] + p[2] * axis[2];
                let cloud = fbm(at(p, 3.2), 6);
                let band = (-(off * 3.6 + (cloud - 0.5) * 1.3).powi(2)).exp();
                let dust = smoothstep(0.50, 0.66, fbm(at(p, 5.5), 5)) * (-(off * 9.0).powi(2)).exp();
                let hue = fbm([p[0] * 1.3 + 8.0, p[1] * 1.3, p[2] * 1.3], 3);
                let tint = gradient(&[0x1b2a6b, 0x4b2a74, 0x7a2348, 0x6e3a2c], hue * 2.2 - 0.6);
                let glow = band * (0.10 + 0.52 * cloud.powi(2)) * (1.0 - 0.72 * dust);
                let base = [0.010, 0.012, 0.026];
                opaque(std::array::from_fn(|i| base[i] + tint[i] * glow * 1.15))
            })),
            rings: {
                let width = 512;
                let mut pixels = Vec::new();
                for row in 0..2 {
                    let _ = row;
                    for x in 0..width {
                        let t = x as f32 / width as f32;
                        let fine = noise([t * 70.0, 3.0, 1.0]) * 0.6 + noise([t * 190.0, 8.0, 5.0]) * 0.4;
                        let inner = smoothstep(0.0, 0.10, t) * 0.32;
                        let bright = smoothstep(0.20, 0.27, t) * 0.62;
                        let gap = 1.0 - 0.97 * smoothstep(0.655, 0.665, t) * (1.0 - smoothstep(0.715, 0.725, t));
                        let thin = 1.0 - 0.9 * smoothstep(0.915, 0.92, t) * (1.0 - smoothstep(0.932, 0.937, t));
                        let edge = 1.0 - smoothstep(0.975, 1.0, t);
                        let color = gradient(&[0x8d7a63, 0xcbb48e, 0xf1dfba, 0xd9c7a6, 0xb6a58c], t + 0.15 * (fine - 0.5));
                        let alpha = (inner + bright) * (0.55 + 0.75 * fine) * gap * thin * edge;
                        pixels.extend(bytes([color[0], color[1], color[2], alpha]));
                    }
                }
                SgfxTexture::rgba8(width, 2, pixels)
            },
            glow: radial(256, |r| (1.0 - r).max(0.0).powf(2.6)),
            air: radial(512, |r| {
                if r < AIR_EDGE {
                    0.12 + 0.62 * (r / AIR_EDGE).powi(7)
                } else {
                    let out = (r - AIR_EDGE) / (1.0 - AIR_EDGE);
                    0.74 * (1.0 - out).powf(3.2)
                }
            }),
            flare: radial(256, |r| {
                0.5 * (-((r - 0.82) / 0.05).powi(2)).exp() + 0.22 * (1.0 - smoothstep(0.7, 0.86, r))
            }),
            wave: radial(512, |r| {
                let front = (-((r - 0.93) / 0.022).powi(2)).exp();
                front + 0.42 * smoothstep(0.30, 0.93, r) * (1.0 - smoothstep(0.93, 0.99, r))
            }),
        }
    }
}

/// Small portraits of all bodies for buttons, lists and dragging.
pub fn portraits() -> Vec<Image> {
    const SIDE: u32 = 192;
    (0..BODIES.len())
        .map(|body| {
            let extent = if body == SATURN { 2.05 } else { 1.06 };
            let mut pixels = Vec::with_capacity((SIDE * SIDE) as usize);
            for i in 0..SIDE * SIDE {
                let x = ((i % SIDE) as f32 + 0.5) / SIDE as f32 * 2.0 - 1.0;
                let y = 1.0 - ((i / SIDE) as f32 + 0.5) / SIDE as f32 * 2.0;
                pixels.push(portrait_pixel(body, x * extent, y * extent, extent * 2.0 / SIDE as f32));
            }
            Image::new(ImageSource::Bitmap(BitmapImage::from_bgra(pixels, SIDE, SIDE)))
        })
        .collect()
}

fn portrait_pixel(body: usize, x: f32, y: f32, texel: f32) -> u32 {
    let r = (x * x + y * y).sqrt();
    let cover = ((1.0 - r) / texel + 0.5).clamp(0.0, 1.0);
    let mut color = [0.0; 3];
    if cover > 0.0 {
        let z = (1.0 - (r * r).min(1.0)).sqrt();
        let normal = [x / r.max(1.0), y / r.max(1.0), z];
        let (s, c) = 0.38f32.sin_cos();
        let turned = [normal[0] * c + normal[1] * s, normal[1] * c - normal[0] * s, normal[2]];
        color = surface(body, turned);
        let light = (-0.55 * normal[0] + 0.62 * normal[1] + 0.56 * normal[2]).max(0.0);
        let shade = if body == SUN { 0.72 + 0.5 * z } else { 0.05 + 1.22 * light };
        let rim = (1.0 - z).powi(3) * if body == SUN { 0.0 } else { 0.5 * (0.2 + light) };
        color = std::array::from_fn(|i| (color[i] * shade + BODIES[body].accent[i] * rim).min(1.0));
    }
    let mut alpha = cover;
    if body == SATURN {
        // An ellipse in front of the lower half and behind the upper one.
        let (s, c) = 0.38f32.sin_cos();
        let (u, v) = (x * c + y * s, (y * c - x * s) / 0.32);
        let t = ((u * u + v * v).sqrt() - 1.22) / 0.78;
        let ring = smoothstep(0.0, 0.05, t) * (1.0 - smoothstep(0.93, 1.0, t))
            * (1.0 - 0.8 * smoothstep(0.60, 0.63, t) * (1.0 - smoothstep(0.68, 0.71, t))) * 0.92;
        let ring = if v > 0.0 { ring * (1.0 - cover) } else { ring };
        color = mix(color, hex(0xe6d2a8), ring / (ring + alpha * (1.0 - ring)).max(1e-4));
        alpha = ring + alpha * (1.0 - ring);
    }
    let [r, g, b, a] = bytes([color[0], color[1], color[2], alpha]).map(u32::from);
    a << 24 | r << 16 | g << 8 | b
}
