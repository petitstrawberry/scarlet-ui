//! Folded cloth from many curves, each of them filled down to the lower edge.
use scarlet_ui_core::prelude::*;

/// A curve from the left to the right: the height at some places, from 0 to 1.
type Edge = &'static [f32];

/// Cloth between two edges. The colors go from the first edge to the second.
#[derive(Clone, PartialEq)]
pub struct Fold {
    pub from: Edge,
    pub to: Edge,
    pub colors: Vec<(f32, Color)>,
    pub steps: usize,
}

pub fn hex(value: u32) -> Color {
    Color::rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

pub fn blend(a: Color, b: Color, part: f32) -> Color {
    let mix = |a: f32, b: f32| a + (b - a) * part;
    Color::rgba_f32(mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b), mix(a.a, b.a))
}

pub fn shade(colors: &[(f32, Color)], at: f32) -> Color {
    let next = colors.iter().position(|(place, _)| *place >= at);
    match next {
        None => colors[colors.len() - 1].1,
        Some(0) => colors[0].1,
        Some(next) => {
            let ((from, a), (to, b)) = (colors[next - 1], colors[next]);
            let part = (at - from) / (to - from);
            blend(a, b, part * part * (3.0 - 2.0 * part))
        }
    }
}

/// A smooth line through evenly spaced points.
fn height(edge: Edge, at: f32) -> f32 {
    let place = at * (edge.len() - 1) as f32;
    let index = (place as usize).min(edge.len() - 2);
    let t = place - index as f32;
    let point = |offset: isize| {
        let last = edge.len() as isize - 1;
        edge[(index as isize + offset).clamp(0, last) as usize]
    };
    let (a, b, c, d) = (point(-1), point(0), point(1), point(2));
    b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
}

pub fn draw(ctx: &mut PaintContext<'_>, size: Size, folds: &[Fold]) {
    for fold in folds {
        for step in 0..=fold.steps {
            let part = step as f32 / fold.steps as f32;
            let mut line: Vec<Point> = (0..=160)
                .map(|index| {
                    let x = index as f32 / 160.0;
                    let (a, b) = (height(fold.from, x), height(fold.to, x));
                    Point::new(x * size.width, (a + (b - a) * part) * size.height)
                })
                .collect();
            line.push(Point::new(size.width, size.height));
            line.push(Point::new(0.0, size.height));
            ctx.fill_path(line, shade(&fold.colors, part));
        }
    }
}

pub fn view(background: Color, folds: Vec<Fold>) -> impl View + Clone {
    Drawing::of((background, folds), |ctx, size, (background, folds)| {
        ctx.fill_rect(
            Rect::from_xywh(0.0, 0.0, size.width, size.height),
            *background,
        );
        draw(ctx, size, folds);
    })
}
