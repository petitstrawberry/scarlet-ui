//! Bounded screen-space glass optics shared by CPU and SGFX renderers.
//!
//! Technique references: kube.io/blog/liquid-glass-css-svg/ (convex bezel,
//! Snell displacement) and iyinchao/liquid-glass-studio (directional rim).
//! This is an independent approximation, not Apple's optical implementation.
use crate::geometry::{Point, Rect};
use core::sync::atomic::{AtomicU8, Ordering};

// Layer review C: tighten the near-edge stage while preserving the outer drop shadow.
const CONTOUR_LINE_TOP: f32 = 0.11;
const CONTOUR_LINE_SIDE: f32 = 0.20;
const CONTOUR_NEAR_TOP: f32 = 1.75;
const CONTOUR_NEAR_SIDE: f32 = 2.5;
const CONTOUR_NEAR_STRENGTH: f32 = 0.06;

/// Application-wide quality ceiling for built-in glass materials.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
#[non_exhaustive]
pub enum GlassQuality {
    /// Translucent tint only: no backdrop copy, blur, or refraction.
    TintOnly = 0,
    /// Bounded backdrop blur with a uniform tint.
    Frosted = 1,
    /// Bounded blur plus convex edge refraction and a directional rim.
    #[default]
    Refractive = 2,
}
static QUALITY: AtomicU8 = AtomicU8::new(GlassQuality::Refractive as u8);

/// Set the material quality ceiling. Request a scene redraw after changing it.
/// Existing resource-budget fallbacks still apply independently of this choice.
pub fn set_glass_quality(quality: GlassQuality) {
    QUALITY.store(quality as u8, Ordering::Relaxed);
}
pub fn glass_quality() -> GlassQuality {
    match QUALITY.load(Ordering::Relaxed) {
        0 => GlassQuality::TintOnly,
        1 => GlassQuality::Frosted,
        _ => GlassQuality::Refractive,
    }
}

/// What the mark of the selected tab turns into while it is held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
#[repr(u8)]
pub enum GlassLens {
    /// A drop of colored gel. It has the color of the mark, only denser.
    #[default]
    Drop = 0,
    /// A clear bubble with the colors of a soap film around it.
    SoapBubble = 1,
}
static LENS: AtomicU8 = AtomicU8::new(GlassLens::Drop as u8);

/// Set the lens of all tab and navigation bars, segmented pickers and
/// [selection marks](crate::ViewExt::selection_mark). It is used from the next
/// time that they are drawn.
pub fn set_glass_lens(lens: GlassLens) {
    LENS.store(lens as u8, Ordering::Relaxed);
}
pub fn glass_lens() -> GlassLens {
    match LENS.load(Ordering::Relaxed) {
        1 => GlassLens::SoapBubble,
        _ => GlassLens::Drop,
    }
}

/// A lens as the refraction of a paint command. That of ordinary glass is at
/// most 1, and a renderer that does not know lenses draws them as such.
pub(crate) fn encoded_lens(lens: GlassLens, amount: f32) -> f32 {
    2.0 + 2.0 * f32::from(lens as u8) + amount.clamp(0.0, 1.0)
}

/// The lens that a refraction stands for, and how much of it there is.
#[doc(hidden)]
pub fn decoded_lens(refraction: f32) -> Option<(GlassLens, f32)> {
    match refraction {
        2.0..4.0 => Some((GlassLens::Drop, (refraction - 2.0).min(1.0))),
        4.0..=5.0 => Some((GlassLens::SoapBubble, refraction - 4.0)),
        _ => None,
    }
}

/// The refraction of the ordinary glass that comes closest.
#[doc(hidden)]
pub fn plain_refraction(rect: Rect, refraction: f32) -> f32 {
    match decoded_lens(refraction) {
        // A low lens would throw pieces of its label onto its own rim.
        Some((_, amount)) => amount * (rect.size.height / 64.0).min(1.0) * 0.45,
        None => refraction.clamp(0.0, 1.0),
    }
}

fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The colors of a thin film, which come again when its thickness grows by 1.
fn film(thickness: f32) -> [f32; 3] {
    [0.0, 0.33, 0.67]
        .map(|phase| 0.5 + 0.5 * libm::cosf(2.0 * core::f32::consts::PI * (thickness + phase)))
}

/// A pixel of a lens. All places are in pixels, and colors premultiplied and
/// up to 1. `take` reads what is behind the lens. The shader is the same.
pub(crate) fn lens_pixel(
    rect: Rect,
    radius: f32,
    scale: f32,
    at: Point,
    (lens, amount): (GlassLens, f32),
    take: impl Fn(Point) -> [f32; 4],
) -> [f32; 4] {
    let (distance, nx, ny) = glass_edge(rect, radius, at);
    let distance = distance.max(0.0);
    let half = rect.size.width.min(rect.size.height) * 0.5;
    let (band, bend, parting) = match lens {
        GlassLens::Drop => (0.95, 0.90, 0.05),
        GlassLens::SoapBubble => (0.85, 0.95, 0.14),
    };
    // It bends most at its ends. The label is close to the other edges.
    let band = half * (0.36 + (band - 0.36) * nx * nx);
    let x = (1.0 - distance / band.max(0.0001)).clamp(0.0, 1.0);
    let shift = band * bend * x * x * amount;
    let moved = |shift: f32| take(Point::new(at.x + nx * shift, at.y + ny * shift));
    let mut color = moved(shift);
    if x > 0.0 {
        color[0] = moved(shift * (1.0 - parting))[0];
        color[2] = moved(shift * (1.0 + parting))[2];
    }
    let alpha = color[3];
    let mix = |color: &mut [f32; 4], to: [f32; 3], share: f32| {
        for (value, to) in color.iter_mut().zip(to) {
            *value += (to - *value) * share;
        }
    };
    let white = [alpha; 3];
    // What is dark glows in its own color, where what is pale turns white.
    let pale = (0.2126 * color[0] + 0.7152 * color[1] + 0.0722 * color[2]).clamp(0.0, 1.0);
    let from_edge = distance / half.max(0.0001);
    match lens {
        GlassLens::Drop => {
            let t = (1.0 - from_edge / 0.62).clamp(0.0, 1.0);
            // The light comes from above, through the drop, and gathers below.
            // The shade has a deeper color and is not gray.
            let shade = 0.37 * t * t * (0.35 + 0.65 * (ny * 0.8 + 0.3).clamp(0.0, 1.0));
            let deep = [color[0], color[1], color[2]].map(|value| value * value * value);
            mix(&mut color, deep, shade * amount);
            let glow = [color[0], color[1], color[2]].map(|value| {
                let own = (value * 2.2).min(alpha);
                own + (alpha - own) * pale
            });
            let light = 0.68 * t * smoothstep(0.1, 1.0, -ny);
            mix(&mut color, glow, light * amount);
            let dx = (at.x - rect.left() - 0.72 * half) / (0.27 * half);
            let dy = (at.y - rect.top() - 0.42 * half) / (0.1 * half);
            let spot = 1.0 - smoothstep(0.6, 1.1, libm::sqrtf(dx * dx + dy * dy));
            mix(&mut color, white, 0.71 * spot * amount);
            let line = (0.5 * scale - distance + 0.5).clamp(0.0, 1.0);
            mix(&mut color, [0.0; 3], 0.08 * line * amount);
        }
        GlassLens::SoapBubble => {
            let t = (1.0 - from_edge / 0.55).clamp(0.0, 1.0);
            let along = (at.x - rect.left()) / rect.size.width * 0.9
                + (at.y - rect.top()) / rect.size.height * 0.6;
            let film = film(along + from_edge * 1.1);
            let colored = core::array::from_fn(|c| {
                let on_dark = 0.5 * film[c] * (1.0 - pale) * alpha;
                (color[c] * (0.64 + 0.36 * film[c]) + on_dark).min(alpha)
            });
            mix(&mut color, colored, 0.9 * t * t * amount);
            let shine = (1.0 - (distance - 2.2 * scale).abs() / (1.4 * scale)).clamp(0.0, 1.0);
            mix(&mut color, white, 0.8 * shine * ny.abs() * amount);
        }
    }
    color
}

/// Inward unit normal and distance to a rounded rectangle's boundary.
/// Coordinates must be finite; radius is clamped to the rectangle.
#[doc(hidden)]
pub fn glass_edge(rect: Rect, radius: f32, p: Point) -> (f32, f32, f32) {
    let hx = rect.size.width * 0.5;
    let hy = rect.size.height * 0.5;
    let r = radius.max(0.0).min(hx).min(hy);
    let x = p.x - rect.origin.x - hx;
    let y = p.y - rect.origin.y - hy;
    let qx = x.abs() - hx + r;
    let qy = y.abs() - hy + r;
    let sx = if x < 0.0 { -1.0 } else { 1.0 };
    let sy = if y < 0.0 { -1.0 } else { 1.0 };
    if qx > 0.0 && qy > 0.0 {
        let length = libm::sqrtf(qx * qx + qy * qy);
        (r - length, -sx * qx / length, -sy * qy / length)
    } else if qx > qy {
        (r - qx, -sx, 0.0)
    } else {
        (r - qy, 0.0, -sy)
    }
}

/// Width of the curved shoulder, independent of optical thickness.
#[doc(hidden)]
pub fn glass_bezel(rect: Rect, radius: f32) -> f32 {
    (radius * 1.5)
        .clamp(16.0, 24.0)
        .min(rect.size.width * 0.35)
        .min(rect.size.height * 0.35)
        .max(0.0)
}

/// How far the shoulder moves what is behind it, at a distance from the edge.
pub(crate) fn glass_shift(distance: f32, bezel: f32) -> f32 {
    if bezel <= 0.0 || distance >= bezel {
        return 0.0;
    }
    // Normal incidence at the flat center, grazing incidence at the rim.
    // Snell's law, n_air/n_glass = 1/1.5; no ray marching or dispersion.
    let t = (1.0 - distance / bezel).clamp(0.0, 0.98);
    let sin_i = t * t;
    let cos_i = libm::sqrtf(1.0 - sin_i * sin_i);
    let sin_t = sin_i / 1.5;
    let cos_t = libm::sqrtf(1.0 - sin_t * sin_t);
    let tangent = (sin_i * cos_t - cos_i * sin_t) / (cos_i * cos_t + sin_i * sin_t);
    // Widen the transition, not the maximum displacement or capture halo.
    let thickness = bezel.min(12.0);
    (tangent * thickness * 1.65).min(thickness * 1.4)
}

/// Sample the broader curved edge while keeping optical thickness bounded.
#[doc(hidden)]
pub fn glass_sample(rect: Rect, radius: f32, p: Point, strength: f32) -> Point {
    let strength = strength.clamp(0.0, 1.0);
    let bezel = glass_bezel(rect, radius);
    if strength == 0.0 || bezel <= 0.0 {
        return p;
    }
    let (distance, nx, ny) = glass_edge(rect, radius, p);
    // Rounded-contour vertices can land a few ulps outside the boundary.
    // Treat these as grazing incidence rather than discontinuously losing the lens.
    if distance >= bezel || distance < -0.001 {
        return p;
    }
    let shift = glass_shift(distance, bezel) * strength;
    Point::new(p.x + nx * shift, p.y + ny * shift)
}

/// Compatibility helper for the default curved shoulder.
#[doc(hidden)]
pub fn glass_reflection(distance: f32, inward_x: f32, inward_y: f32) -> f32 {
    glass_surface_reflection(distance, inward_x, inward_y, 16.)
}

/// Legacy narrow-boundary parameters, retained for source compatibility.
/// Built-in materials use `glass_surface_layers_at_scale`, without this outline.
/// Both values vary around the
/// contour: the key-lit corner is broader/brighter, the opposing return weaker,
/// and the sides between them nearly disappear. Width is in logical pixels.
#[doc(hidden)]
pub fn glass_highlight_edge(inward_x: f32, inward_y: f32) -> (f32, f32) {
    let facing = (inward_x * 0.6 + inward_y * 0.8).clamp(-1., 1.);
    let key2 = facing.max(0.) * facing.max(0.);
    let fill2 = (-facing).max(0.) * (-facing).max(0.);
    let key = key2 * key2;
    let fill = fill2 * fill2;
    (
        0.35 + 0.80 * key + 0.35 * fill,
        0.04 + 0.74 * key + 0.40 * fill,
    )
}

/// Width of the smooth near-edge shadow and opacity of the separate fine line.
/// The near-edge falloff remains present behind the sharper contour.
#[doc(hidden)]
pub fn glass_contour_edge(inward_x: f32, inward_y: f32) -> (f32, f32) {
    let side = inward_x * inward_x;
    // Reach the first interior sample even when a 1x edge falls on a pixel
    // center, while keeping both horizontal rims finer than the side contour.
    (
        CONTOUR_NEAR_TOP + (CONTOUR_NEAR_SIDE - CONTOUR_NEAR_TOP) * side,
        CONTOUR_LINE_TOP
            + (CONTOUR_LINE_SIDE - CONTOUR_LINE_TOP) * side
            + 0.015 * (-inward_y).max(0.),
    )
}

/// Contour widths are rounded in device pixels before the normal interpolates
/// them around each corner. Both cardinal widths survive fractional scaling.
#[doc(hidden)]
pub fn glass_contour_width(inward_x: f32, scale: f32) -> f32 {
    let scale = scale.max(0.001);
    let top = libm::roundf(scale * 0.5).max(1.);
    let side = (libm::roundf(scale).max(top + 1.) - 1.).max(1.);
    (top + (side - top) * inward_x * inward_x) / scale
}

/// Signed compatibility approximation of the curved shoulder and contour.
/// Built-in renderers composite `glass_surface_layers_at_scale` independently
/// so light cannot cancel the fine contour before blending with the backdrop.
#[doc(hidden)]
pub fn glass_surface_reflection(distance: f32, inward_x: f32, inward_y: f32, bezel: f32) -> f32 {
    glass_surface_reflection_at_scale(distance, inward_x, inward_y, bezel, 1.)
}

/// Scale-aware signed compatibility approximation; use independent layers
/// below for rendering.
#[doc(hidden)]
pub fn glass_surface_reflection_at_scale(
    distance: f32,
    inward_x: f32,
    inward_y: f32,
    bezel: f32,
    scale: f32,
) -> f32 {
    let (light, near, line) =
        glass_surface_layers_at_scale(distance, inward_x, inward_y, bezel, scale);
    light - near - line
}

/// Independent light, near-edge shade, and fine contour opacities. Composite
/// near shade, light, then contour; subtracting opacities erases a dark contour
/// even when white light cannot brighten an already pale backdrop.
#[doc(hidden)]
pub fn glass_surface_layers_at_scale(
    distance: f32,
    inward_x: f32,
    inward_y: f32,
    bezel: f32,
    scale: f32,
) -> (f32, f32, f32) {
    if distance < 0. || bezel <= 0. || distance >= bezel {
        return (0., 0., 0.);
    }
    let t = (1. - distance / bezel).clamp(0., 1.);
    let normal_xy = t * t;
    let normal_z = libm::sqrtf((1. - normal_xy * normal_xy).max(0.));
    let direction = (inward_x * 0.6 + inward_y * 0.8).clamp(-1., 1.);
    let lobe = |cosine: f32| {
        let x = cosine.clamp(0., 1.);
        let x2 = x * x;
        let x4 = x2 * x2;
        let x8 = x4 * x4;
        x8
    };
    let key = lobe(direction * normal_xy * 0.85 + normal_z * 0.5267827);
    let fill = lobe(-direction * normal_xy * 0.94 + normal_z * 0.34117445);
    let grazing = 1. - normal_z;
    let grazing2 = grazing * grazing;
    let fresnel = grazing2 * grazing2 * grazing;
    let horizontal = inward_y * inward_y;
    let surface = (0.012 * fresnel + (0.16 * key + 0.06 * fill) * normal_xy) * horizontal;
    let (near_shadow, line_shadow) =
        glass_shadow_layers(distance, inward_x, inward_y, bezel, scale);
    (
        surface + glass_rim_light_inset(distance, inward_x, inward_y, bezel, scale),
        near_shadow,
        line_shadow,
    )
}

// Original narrow light component, retained independently of the C shadow stages.
fn glass_rim_light(distance: f32, inward_x: f32, inward_y: f32, bezel: f32) -> f32 {
    if distance < 0. || bezel <= 0. {
        return 0.;
    }
    let width = (1.25 + 0.50 * inward_x * inward_x).min(bezel * 0.10);
    let fade = (1. - distance / width).clamp(0., 1.);
    (0.34 - 0.06 * (-inward_y).max(0.)) * inward_y * inward_y * fade * fade * (3. - 2. * fade)
}

// Translate only the narrow light by one device pixel. Its new inner boundary
// needs the same one-pixel coverage ramp formerly supplied by the silhouette.
fn glass_rim_light_inset(
    distance: f32,
    inward_x: f32,
    inward_y: f32,
    bezel: f32,
    scale: f32,
) -> f32 {
    let scale = scale.max(0.001);
    let shifted = distance - 1. / scale;
    let entry = (shifted * scale + 0.5).clamp(0., 1.);
    glass_rim_light(shifted.max(0.), inward_x, inward_y, bezel) * entry
}

fn glass_shadow_layers(
    distance: f32,
    inward_x: f32,
    inward_y: f32,
    bezel: f32,
    scale: f32,
) -> (f32, f32) {
    let (near_width, line_opacity) = glass_contour_edge(inward_x, inward_y);
    let near_width = near_width.min(bezel).max(0.0001);
    let near = (1. - distance / near_width).clamp(0., 1.);
    let near_shadow = CONTOUR_NEAR_STRENGTH * near * near * (3. - 2. * near);
    let scale = scale.max(0.001);
    let line_width = glass_contour_width(inward_x, scale).min(bezel);
    let line = ((line_width - distance) * scale + 0.5).clamp(0., 1.);
    (near_shadow, line_opacity * line)
}

/// What a tint makes of what is behind it. Both are premultiplied, `one` is
/// the full value of a channel.
///
/// More of the color shows than of the shape: text stays legible, as that
/// depends on how bright its background is, and the glass still looks like one.
pub(crate) fn glass_material(tint: [f32; 4], behind: [f32; 4], one: f32) -> [f32; 4] {
    let through = 1.0 - tint[3] / one;
    let vivid = through.max((3.0 * through).min(0.5));
    let gray = 0.2126 * behind[0] + 0.7152 * behind[1] + 0.0722 * behind[2];
    let alpha = tint[3] + behind[3] * through;
    let color = |c: usize| {
        (tint[c] + gray * through + (behind[c] - gray) * vivid).clamp(0.0, alpha.max(0.0))
    };
    [color(0), color(1), color(2), alpha]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn light_reflects_across_the_curved_surface_not_only_the_outline() {
        let bezel = 20.;
        let reflection = |d, x, y| glass_surface_reflection(d, x, y, bezel);
        assert!(reflection(3., 0.6, 0.8) > reflection(3., -0.8, 0.6));
        assert!(reflection(3., -0.6, -0.8) > 0.01);
        assert_eq!(reflection(bezel, 0., 1.), 0.);
        assert_eq!(reflection(-1., 0., 1.), 0.);
        for i in 0..100 {
            let value = reflection(i as f32 * bezel / 100., 0., 1.);
            assert!((-0.35..=0.36).contains(&value));
        }
    }
    #[test]
    fn side_contours_are_firmer_while_horizontal_shoulders_carry_light() {
        let reflection = |d, x, y| glass_surface_reflection(d, x, y, 20.);
        assert!(reflection(0., 1., 0.) < reflection(0., 0., 1.));
        assert!(reflection(0., -1., 0.) < reflection(0., 0., -1.));
        assert_eq!(reflection(4., 1., 0.), 0.);
        assert!(reflection(2., 0., 1.) > 0.01);
        for angle in 0..72 {
            let a = angle as f32 * core::f32::consts::TAU / 72.;
            for step in 0..100 {
                let value = reflection(step as f32 * 0.2, libm::cosf(a), libm::sinf(a));
                assert!((-0.35..=0.36).contains(&value));
            }
        }
    }
    #[test]
    fn horizontal_rim_light_keeps_its_original_width_and_strength() {
        assert!((glass_rim_light(0., 0., 1., 20.) - 0.34).abs() < 0.0001);
        assert!((glass_rim_light(0., 0., -1., 20.) - 0.28).abs() < 0.0001);
        assert!((glass_rim_light(0.625, 0., 1., 20.) - 0.17).abs() < 0.0001);
        for y in [-1., 1.] {
            assert_eq!(glass_rim_light(1.25, 0., y, 20.), 0.);
            assert!(glass_surface_reflection_at_scale(0., 0., y, 20., 2.) < 0.);
        }
        assert_eq!(glass_rim_light(0., 1., 0., 20.), 0.);
    }
    #[test]
    fn rim_light_translates_one_device_pixel_without_widening_or_recoloring() {
        for scale in [0.75, 1., 1.25, 1.5, 2., 3.] {
            for (x, y) in [(0., 1.), (0., -1.), (0.6, 0.8)] {
                assert_eq!(glass_rim_light_inset(0.5 / scale, x, y, 20., scale), 0.);
                for pixel in 0..8 {
                    let original = glass_rim_light((pixel as f32 + 0.5) / scale, x, y, 20.);
                    let shifted =
                        glass_rim_light_inset((pixel as f32 + 1.5) / scale, x, y, 20., scale);
                    assert!((original - shifted).abs() < 0.00001);
                }
            }
        }
    }
    #[test]
    fn fine_shadow_near_shadow_and_soft_light_coexist() {
        let scale = 2.;
        for (x, y) in [(0., 1.), (0., -1.), (1., 0.), (-1., 0.)] {
            let (near, line) = glass_shadow_layers(0.25, x, y, 20., scale);
            assert!(near > 0. && line > 0.);
            let width = glass_contour_width(x, scale);
            let (near, line) = glass_shadow_layers(width + 0.5, x, y, 20., scale);
            assert!(
                near > 0.,
                "soft near-edge shadow must survive past the fine line"
            );
            assert_eq!(line, 0.);
        }
        assert!(glass_surface_reflection_at_scale(4., 0., 1., 20., scale) > 0.01);
    }
    #[test]
    fn side_shadow_loses_one_device_pixel_while_horizontal_width_stays_fixed() {
        for (scale, expected_top, expected_side) in [
            (0.75, 1., 1.),
            (1., 1., 1.),
            (1.25, 1., 1.),
            (1.5, 1., 1.),
            (2., 1., 1.),
            (3., 2., 2.),
            (4., 2., 3.),
        ] {
            assert_eq!(glass_contour_width(0., scale) * scale, expected_top);
            assert_eq!(glass_contour_width(1., scale) * scale, expected_side);
        }
    }
    #[test]
    fn curvature_extends_past_small_corners_without_increasing_displacement_limit() {
        let rect = Rect::from_xywh(0., 0., 240., 100.);
        let inner_edge = Point::new(120., 14.);
        assert!(glass_sample(rect, 8., inner_edge, 1.).y > inner_edge.y);
        for radius in [0., 8., 28.] {
            for y in 0..50 {
                let p = Point::new(120., y as f32 + 0.5);
                let sample = glass_sample(rect, radius, p, 1.);
                assert!((sample.y - p.y).abs() <= 12. * 1.4);
                assert_eq!(sample.x, p.x);
            }
        }
    }

    #[test]
    fn convex_samples_stay_bounded_and_leave_center_undisturbed() {
        for (w, h) in [(100.0, 36.0), (180.0, 600.0), (4.0, 4.0)] {
            let r = Rect::from_xywh(13.0, 17.0, w, h);
            let center = Point::new(13.0 + w / 2.0, 17.0 + h / 2.0);
            assert_eq!(glass_sample(r, 12.0, center, 1.0), center);
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let p = Point::new(13.0 + x as f32 + 0.5, 17.0 + y as f32 + 0.5);
                    let s = glass_sample(r, 12.0, p, 1.0);
                    assert!(
                        s.x >= r.left() && s.x <= r.right() && s.y >= r.top() && s.y <= r.bottom()
                    );
                    assert_eq!(glass_sample(r, 12.0, p, 0.0), p);
                }
            }
        }
        let r = Rect::from_xywh(0.0, 0.0, 100.0, 36.0);
        assert!(glass_sample(r, 12.0, Point::new(50.0, 1.0), 1.0).y > 1.0);
    }
}
