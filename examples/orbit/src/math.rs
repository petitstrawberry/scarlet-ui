//! The small amount of linear algebra a perspective scene needs.
//!
//! Matrices are column-major and map to clip space with depth 0 to 1, which is
//! what `SgfxCanvasDraw` expects.

pub type Vec3 = [f32; 3];
pub type Mat4 = [f32; 16];

pub const IDENTITY: Mat4 = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
];

pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn scale(a: Vec3, s: f32) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub fn length(a: Vec3) -> f32 {
    dot(a, a).sqrt()
}
pub fn normalize(a: Vec3) -> Vec3 {
    scale(a, 1.0 / length(a).max(1e-6))
}
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
pub fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The same angle, moved by whole turns to be as near as possible to `near`.
pub fn nearest_turn(angle: f32, near: f32) -> f32 {
    angle + ((near - angle) / std::f32::consts::TAU).round() * std::f32::consts::TAU
}

pub fn mul(lhs: Mat4, rhs: Mat4) -> Mat4 {
    std::array::from_fn(|i| {
        let (column, row) = (i / 4, i % 4);
        (0..4).map(|k| lhs[k * 4 + row] * rhs[column * 4 + k]).sum()
    })
}
pub fn transform(m: &Mat4, p: Vec3) -> [f32; 4] {
    std::array::from_fn(|row| m[row] * p[0] + m[4 + row] * p[1] + m[8 + row] * p[2] + m[12 + row])
}
pub fn translation(p: Vec3) -> Mat4 {
    let mut m = IDENTITY;
    m[12..15].copy_from_slice(&p);
    m
}
pub fn scaling(s: f32) -> Mat4 {
    basis([s, 0., 0.], [0., s, 0.], [0., 0., s], [0.; 3])
}
/// The matrix that maps the axes to `x`, `y` and `z` and the origin to `at`.
pub fn basis(x: Vec3, y: Vec3, z: Vec3, at: Vec3) -> Mat4 {
    [
        x[0], x[1], x[2], 0., y[0], y[1], y[2], 0., z[0], z[1], z[2], 0., at[0], at[1], at[2], 1.,
    ]
}
pub fn rotation_x(a: f32) -> Mat4 {
    let (s, c) = a.sin_cos();
    basis([1., 0., 0.], [0., c, s], [0., -s, c], [0.; 3])
}
pub fn rotation_y(a: f32) -> Mat4 {
    let (s, c) = a.sin_cos();
    basis([c, 0., -s], [0., 1., 0.], [s, 0., c], [0.; 3])
}
pub fn rotation_z(a: f32) -> Mat4 {
    let (s, c) = a.sin_cos();
    basis([c, s, 0.], [-s, c, 0.], [0., 0., 1.], [0.; 3])
}
pub fn perspective(fov_y: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let f = 1.0 / (fov_y * 0.5).tan();
    [
        f / aspect,
        0.,
        0.,
        0.,
        0.,
        f,
        0.,
        0.,
        0.,
        0.,
        far / (near - far),
        -1.,
        0.,
        0.,
        near * far / (near - far),
        0.,
    ]
}
/// Give everything drawn with `m` the same depth, between 0 and 1.
pub fn at_depth(mut m: Mat4, depth: f32) -> Mat4 {
    for column in 0..4 {
        m[column * 4 + 2] = m[column * 4 + 3] * depth;
    }
    m
}

/// A camera that looks at a point.
#[derive(Clone, Copy)]
pub struct Camera {
    pub eye: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    /// From the point that is looked at to the eye.
    pub back: Vec3,
    pub view_projection: Mat4,
    /// Without the position of the eye, for what is infinitely far away.
    pub sky_projection: Mat4,
}

impl Camera {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        target: Vec3,
        yaw: f32,
        pitch: f32,
        roll: f32,
        distance: f32,
        fov: f32,
        aspect: f32,
        shift: [f32; 2],
    ) -> Self {
        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        let back = [cp * cy, sp, cp * sy];
        let level = normalize(cross([0., 1., 0.], back));
        let upright = cross(back, level);
        let (sr, cr) = roll.sin_cos();
        let right = add(scale(level, cr), scale(upright, sr));
        let up = add(scale(upright, cr), scale(level, -sr));
        let eye = add(target, scale(back, distance));
        let near = (distance * 0.05).clamp(0.02, 4.0);
        let mut projection = perspective(fov, aspect, near, 2000.0);
        // Move the vanishing point, so that a panel beside it covers no planet.
        projection[8] = -shift[0];
        projection[9] = -shift[1];
        let turn = [
            right[0], up[0], back[0], 0., right[1], up[1], back[1], 0., right[2], up[2], back[2],
            0., 0., 0., 0., 1.,
        ];
        let sky_projection = mul(projection, turn);
        Self {
            eye,
            right,
            up,
            back,
            view_projection: mul(sky_projection, translation(scale(eye, -1.0))),
            sky_projection,
        }
    }
}

/// Repeatable random numbers from 0 to 1.
pub struct Random(pub u32);

impl Random {
    pub fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / 16_777_216.0
    }
    pub fn between(&mut self, from: f32, to: f32) -> f32 {
        lerp(from, to, self.next())
    }
    /// A direction, evenly distributed over the sphere.
    pub fn direction(&mut self) -> Vec3 {
        let y = self.between(-1.0, 1.0);
        let a = self.next() * std::f32::consts::TAU;
        let r = (1.0 - y * y).max(0.0).sqrt();
        [r * a.cos(), y, r * a.sin()]
    }
}
