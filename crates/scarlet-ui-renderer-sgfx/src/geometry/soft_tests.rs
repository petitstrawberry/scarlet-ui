//! Coverage of soft paths, compared with finely sampled ones.
use super::*;
use std::vec::Vec;

const SIDE: usize = 120;

type Shape = Vec<Point>;

fn tessellator(scale: u32) -> Tessellator {
    let side = SIDE as u32;
    let full = FloatRect::new(0., 0., side as f32, side as f32);
    Tessellator::new(scale, side, side, full).unwrap()
}

/// Alpha at the middle of every pixel after blending the triangles, and how
/// often each was drawn. Follows the fill rule of a GPU, on its 1/256 grid.
fn raster(vertices: &[Vertex]) -> Vec<(f32, u32)> {
    let mut pixels = std::vec![(0.0_f32, 0); SIDE * SIDE];
    for triangle in vertices.as_chunks::<3>().0 {
        let mut p = triangle.map(|v| v.position.map(|x| (f64::from(x) * 256.).round() as i64));
        let mut alpha = triangle.map(|v| v.color[3]);
        let area = |a: [i64; 2], b: [i64; 2], c: [i64; 2]| {
            (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
        };
        let mut size = area(p[0], p[1], p[2]);
        if size == 0 {
            continue;
        }
        if size < 0 {
            p.swap(1, 2);
            alpha.swap(1, 2);
            size = -size;
        }
        let range = |axis: usize| {
            let low = p.iter().map(|p| p[axis]).min().unwrap() / 256 - 1;
            let high = p.iter().map(|p| p[axis]).max().unwrap() / 256 + 1;
            low.clamp(0, SIDE as i64)..high.clamp(0, SIDE as i64)
        };
        for y in range(1) {
            for x in range(0) {
                let at = [x * 256 + 128, y * 256 + 128];
                let sides = [(1, 2), (2, 0), (0, 1)].map(|(a, b)| {
                    let (a, b) = (p[a], p[b]);
                    let value = area(a, b, at);
                    let owns = b[1] < a[1] || (b[1] == a[1] && b[0] > a[0]);
                    (value, value > 0 || (value == 0 && owns))
                });
                if sides.iter().all(|side| side.1) {
                    let a: f32 = (0..3)
                        .map(|i| alpha[i] * sides[i].0 as f32 / size as f32)
                        .sum();
                    let pixel = &mut pixels[y as usize * SIDE + x as usize];
                    pixel.0 = a + pixel.0 * (1. - a);
                    pixel.1 += 1;
                }
            }
        }
    }
    pixels
}

/// Share of each pixel inside a path by the even-odd rule, from 16 times 16
/// samples.
fn sampled(path: &[Point]) -> Vec<f32> {
    let mut counts = std::vec![0; SIDE * SIDE];
    for row in 0..SIDE * 16 {
        let y = (row as f32 + 0.5) / 16.;
        let mut crossings: Vec<f32> = (0..path.len())
            .map(|index| (path[index], path[(index + 1) % path.len()]))
            .filter(|(a, b)| (a.y <= y) != (b.y <= y))
            .map(|(a, b)| a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x))
            .collect();
        crossings.sort_by(f32::total_cmp);
        for pair in crossings.chunks_exact(2) {
            let sample = |x: f32| (x * 16. - 0.5).ceil().clamp(0., (SIDE * 16) as f32) as usize;
            for x in sample(pair[0])..sample(pair[1]) {
                counts[row / 16 * SIDE + x / 16] += 1;
            }
        }
    }
    counts.iter().map(|&count| count as f32 / 256.).collect()
}

/// Mean and largest difference, and by how much the areas differ.
fn differences(actual: &[(f32, u32)], expected: &[f32]) -> (f32, f32, f32) {
    let edges = expected
        .iter()
        .filter(|&&a| a > 0. && a < 1.)
        .count()
        .max(1);
    let (mut total, mut most, mut sum) = (0., 0_f32, 0.);
    for (a, b) in actual.iter().zip(expected) {
        total += (a.0 - b).abs();
        most = most.max((a.0 - b).abs());
        sum += a.0 - b;
    }
    let area: f32 = expected.iter().sum();
    (total / edges as f32, most, sum / area)
}

fn circle(x: f32, y: f32, rx: f32, ry: f32, count: usize) -> Shape {
    (0..count)
        .map(|i| {
            let a = core::f32::consts::TAU * i as f32 / count as f32;
            Point::new(x + rx * a.cos(), y + ry * a.sin())
        })
        .collect()
}

fn points(list: &[(f32, f32)]) -> Shape {
    list.iter().map(|&(x, y)| Point::new(x, y)).collect()
}

fn star(step: usize) -> Shape {
    let corners = circle(60.3, 58.7, 50., 50., 5);
    (0..5).map(|i| corners[i * step % 5]).collect()
}

/// An area under a line that comes down to its base again and again.
fn area_chart() -> Shape {
    let mut path: Shape = (0..=60)
        .map(|i| {
            let x = i as f32;
            Point::new(8. + x * 1.7, 100. - 40. * (x * 0.4).sin().max(0.) - 0.3)
        })
        .collect();
    path.extend(points(&[(110., 100.), (8., 100.)]));
    path
}

fn shapes() -> Vec<(&'static str, Shape)> {
    let mut ring = circle(60., 60., 50., 50., 90);
    ring.push(ring[0]);
    ring.extend(circle(60., 60., 30., 30., 60));
    ring.push(Point::new(90., 60.));
    let blob = |bumps: f32, depth: f32| {
        (0..200)
            .map(|i| {
                let a = core::f32::consts::TAU * i as f32 / 200.;
                let r = 40. * (1. + depth * (bumps * a).cos());
                Point::new(60. + r * a.cos(), 60. + r * a.sin())
            })
            .collect::<Shape>()
    };
    std::vec![
        (
            "triangle",
            points(&[(10.2, 100.7), (55.1, 8.3), (111.4, 90.9)])
        ),
        ("needle", points(&[(5., 5.), (115., 60.), (5., 9.)])),
        (
            "arrow",
            points(&[(10., 10.), (110., 60.), (10., 110.), (40., 60.)])
        ),
        (
            "notch",
            points(&[
                (10., 10.),
                (110., 12.),
                (112., 110.),
                (62., 20.),
                (58., 111.)
            ])
        ),
        ("star", star(2)),
        ("pentagon", star(1)),
        (
            "bow",
            points(&[(10., 20.), (110., 100.), (110., 20.), (10., 90.)])
        ),
        ("ring", ring),
        ("flower", blob(7., 0.3)),
        ("wavy", blob(40., 0.03)),
        ("ellipse", circle(60.4, 60.1, 50., 9., 48)),
        ("dot", circle(60.4, 60.1, 1.6, 1.6, 24)),
        ("chart", area_chart()),
        (
            "sliver",
            points(&[(10., 20.), (110., 50.), (110., 50.6), (10., 20.6)])
        ),
    ]
}

#[test]
fn soft_paths_cover_as_much_of_a_pixel_as_they_should() {
    for (name, path) in shapes() {
        for reverse in [false, true] {
            let mut path = path.clone();
            if reverse {
                path.reverse();
            }
            let mut tess = tessellator(1000);
            tess.fill_path(&path).unwrap().unwrap();
            let expected = sampled(&path);
            let pixels = raster(tess.vertices());
            let (mean, most, area) = differences(&pixels, &expected);
            let mut sharp = tessellator(1000);
            sharp.fill_sharp(&path).unwrap();
            let before = differences(&raster(sharp.vertices()), &expected);
            std::eprintln!(
                "{name}: mean {mean:.3} (sharp {:.3}), most {most:.2}, area {area:+.4}, {} vertices for {} points (sharp {})",
                before.0,
                tess.vertices().len(),
                path.len(),
                sharp.vertices().len(),
            );
            assert!(mean < 0.06, "{name}: {mean}");
            assert!(most < 0.4, "{name}: {most}");
            assert!(
                area.abs() < if name == "dot" { 0.05 } else { 0.01 },
                "{name}: {area}"
            );
            let full = pixels.iter().zip(&expected);
            let holes = full.filter(|(a, b)| **b == 1. && a.1 == 0).count();
            assert_eq!(holes, 0, "{name}");
        }
    }
}

/// Distance to the nearest part of a line.
fn distance(line: &[Point], x: f32, y: f32) -> f32 {
    line.windows(2)
        .map(|pair| {
            let (dx, dy) = (pair[1].x - pair[0].x, pair[1].y - pair[0].y);
            let (px, py) = (x - pair[0].x, y - pair[0].y);
            let along = ((px * dx + py * dy) / (dx * dx + dy * dy)).clamp(0., 1.);
            (px - dx * along).hypot(py - dy * along)
        })
        .fold(f32::MAX, f32::min)
}

fn there_and_back(line: &[Point]) -> Shape {
    let mut path = line.to_vec();
    path.extend(line[1..line.len() - 1].iter().rev());
    path
}

#[test]
fn strokes_cover_nothing_twice() {
    let lines = [
        ("line", points(&[(10., 20.), (105., 70.)])),
        ("check", points(&[(20., 60.), (50., 90.), (100., 25.)])),
        ("sharp", points(&[(20., 20.), (100., 50.), (20., 56.)])),
        (
            "crossing",
            points(&[(20., 20.), (100., 100.), (100., 20.), (20., 100.)]),
        ),
        (
            "wave",
            (0..100)
                .map(|i| Point::new(10. + i as f32, 60. + 40. * (i as f32 * 0.12).sin()))
                .collect(),
        ),
        (
            "noise",
            (0..90)
                .map(|i| Point::new(15. + i as f32, 60. + ((i * 7919) % 61) as f32 - 30.))
                .collect(),
        ),
    ];
    for (name, line) in lines {
        for width in [1., 1.5, 3., 9.] {
            let path = there_and_back(&line);
            let mut tess = tessellator(1000);
            tess.stroke_path(&path, width).unwrap().unwrap();
            let pixels = raster(tess.vertices());
            let half = width / 2.;
            let mut worst = 0_f32;
            for (index, &(alpha, _)) in pixels.iter().enumerate() {
                let (x, y) = ((index % SIDE) as f32 + 0.5, (index / SIDE) as f32 + 0.5);
                let near = distance(&line, x, y);
                if near < half - 0.75 {
                    assert!(alpha > 0.9, "{name} {width}: {alpha} at {x}, {y}");
                }
                // Caps and corners reach farther than the line is wide.
                assert!(
                    near < 2. * half + 1.1 || alpha == 0.,
                    "{name} {width}: {near}"
                );
            }
            // Where all is covered, one layer does it.
            for &(alpha, count) in &pixels {
                if count > 1 && alpha > 0.999 {
                    worst += 1.;
                }
            }
            let covered = pixels.iter().filter(|pixel| pixel.1 > 0).count() as f32;
            std::eprintln!(
                "{name} {width}: {} vertices, {worst} of {covered} pixels twice",
                tess.vertices().len()
            );
            assert!(
                worst <= covered * 0.01,
                "{name} {width}: {worst} of {covered}"
            );
        }
    }
}

#[test]
fn a_shadow_that_spreads_far_keeps_its_round_corners() {
    for (radius, blur, spread) in [(0., 0., 8.), (0., 4., 30.), (6., 0., 30.)] {
        for soft in [0., 0.75] {
            let shadow = Shadow {
                rect: Rect::from_xywh(40., 40., 40., 40.),
                radius,
                blur,
                spread,
                alpha: 1.,
            };
            let mut mesh = tessellator(1000);
            mesh.shadow_raw(shadow, soft).unwrap();
            let covered = raster(mesh.vertices());
            let (outer, corner, _) = shadow.layers().next().unwrap();
            for (index, (alpha, _)) in covered.iter().enumerate() {
                let x = (index % SIDE) as f32 + 0.5;
                let y = (index / SIDE) as f32 + 0.5;
                let (inside, ..) =
                    scarlet_ui_core::glass::glass_edge(outer, corner, Point::new(x, y));
                assert!(
                    inside > -1. || *alpha == 0.,
                    "radius {radius}, blur {blur}, spread {spread}: {alpha} at {x}, {y}"
                );
            }
        }
    }
}

#[test]
fn upright_paths_stay_sharp() {
    let ell = points(&[
        (10., 10.),
        (90., 10.),
        (90., 40.),
        (40., 40.),
        (40., 100.),
        (10., 100.),
    ]);
    for (path, width) in [(&ell, 0.), (&ell, 2.), (&ell[..2].to_vec(), 1.)] {
        let mut tess = tessellator(1000);
        if width == 0. {
            tess.fill_path(path).unwrap().unwrap();
        } else {
            tess.stroke_path(path, width).unwrap().unwrap();
        }
        assert!(tess.vertices().iter().all(|v| v.color[3] == 1.));
        assert!(raster(tess.vertices()).iter().all(|pixel| pixel.1 <= 1));
    }
}

/// A line around a circle, there and back at another radius.
fn band(from: f32, to: f32, turn: f32) -> Shape {
    let arc = |radius: f32, step: usize| {
        let angle = turn * step as f32 / 24.;
        Point::new(60. + radius * angle.cos(), 60. + radius * angle.sin())
    };
    let there = (0..=24).map(|step| arc(from, step));
    there
        .chain((0..=24).rev().map(|step| arc(to, step)))
        .collect()
}

#[test]
fn turned_shapes_have_no_holes() {
    let mut shapes = shapes();
    shapes.push(("band", band(48., 36., 4.6)));
    let mut holes = Vec::new();
    for step in 0..24 {
        let (degrees, scale) = (step as f32 * 15. + 0.7, 0.7 + (step % 7) as f32 * 0.1);
        let middle = Point::new(60., 60.);
        let map = Affine::scale_rotate(scale, scale, degrees, middle);
        for (name, path) in shapes
            .iter()
            .map(|(name, path)| (*name, Some(path)))
            .chain([("circle", None)])
        {
            let mut tess = tessellator(1000);
            let scope = tess.enter_transform(map, 1.).unwrap();
            let round = circle(60., 60., 45., 45., 200);
            match path {
                Some(path) => tess.fill_path(path).unwrap(),
                None => tess
                    .fill_rounded_rect(Rect::from_xywh(15., 15., 90., 90.), 45.)
                    .unwrap(),
            };
            tess.leave_transform(scope);
            let turned: Shape = path
                .unwrap_or(&round)
                .iter()
                .map(|&point| map.apply(point))
                .collect();
            let pixels = raster(tess.vertices());
            for (index, (pixel, expected)) in pixels.iter().zip(sampled(&turned)).enumerate() {
                if expected == 1. && pixel.0 < 0.4 {
                    holes.push((name, degrees, index % SIDE, index / SIDE, pixel.0));
                }
            }
        }
    }
    assert!(holes.is_empty(), "{} holes: {holes:?}", holes.len());
}

#[test]
fn long_lines_need_vertices_for_their_points_only() {
    for count in [500, 4000] {
        let mut y = 60.;
        let line: Shape = (0..count)
            .map(|i| {
                y += (((i * 7919) % 61) as f32 - 30.) * 0.4 / 30.;
                Point::new(5. + 110. * i as f32 / count as f32, y)
            })
            .collect();
        let mut tess = tessellator(4000);
        tess.stroke_path(&there_and_back(&line), 1.).unwrap();
        let vertices = tess.vertices().len();
        std::eprintln!("{count} points: {vertices} vertices");
        assert!(vertices < count * 40, "{vertices}");
    }
}
