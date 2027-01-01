//! Lines of neighbouring cells of a text grid meet, whatever fonts there are.

use scarlet_ui_core::element::RenderObject;
use scarlet_ui_core::graphics::{FontStack, set_current_scale_milli, set_default_font};
use scarlet_ui_core::prelude::*;
use scarlet_ui_core::renderer::{CpuPaintRenderer, PaintCommand, PaintContext};
use scarlet_ui_core::views::TextGridRenderObject;
use scarlet_ui_core::{LayoutConstraints, TextGridBuffer, TextGridCell};

/// The Unicode names of U+2500 to U+257F, without "BOX DRAWINGS".
const NAMES: &str = "\
LIGHT HORIZONTAL
HEAVY HORIZONTAL
LIGHT VERTICAL
HEAVY VERTICAL
LIGHT TRIPLE DASH HORIZONTAL
HEAVY TRIPLE DASH HORIZONTAL
LIGHT TRIPLE DASH VERTICAL
HEAVY TRIPLE DASH VERTICAL
LIGHT QUADRUPLE DASH HORIZONTAL
HEAVY QUADRUPLE DASH HORIZONTAL
LIGHT QUADRUPLE DASH VERTICAL
HEAVY QUADRUPLE DASH VERTICAL
LIGHT DOWN AND RIGHT
DOWN LIGHT AND RIGHT HEAVY
DOWN HEAVY AND RIGHT LIGHT
HEAVY DOWN AND RIGHT
LIGHT DOWN AND LEFT
DOWN LIGHT AND LEFT HEAVY
DOWN HEAVY AND LEFT LIGHT
HEAVY DOWN AND LEFT
LIGHT UP AND RIGHT
UP LIGHT AND RIGHT HEAVY
UP HEAVY AND RIGHT LIGHT
HEAVY UP AND RIGHT
LIGHT UP AND LEFT
UP LIGHT AND LEFT HEAVY
UP HEAVY AND LEFT LIGHT
HEAVY UP AND LEFT
LIGHT VERTICAL AND RIGHT
VERTICAL LIGHT AND RIGHT HEAVY
UP HEAVY AND RIGHT DOWN LIGHT
DOWN HEAVY AND RIGHT UP LIGHT
VERTICAL HEAVY AND RIGHT LIGHT
DOWN LIGHT AND RIGHT UP HEAVY
UP LIGHT AND RIGHT DOWN HEAVY
HEAVY VERTICAL AND RIGHT
LIGHT VERTICAL AND LEFT
VERTICAL LIGHT AND LEFT HEAVY
UP HEAVY AND LEFT DOWN LIGHT
DOWN HEAVY AND LEFT UP LIGHT
VERTICAL HEAVY AND LEFT LIGHT
DOWN LIGHT AND LEFT UP HEAVY
UP LIGHT AND LEFT DOWN HEAVY
HEAVY VERTICAL AND LEFT
LIGHT DOWN AND HORIZONTAL
LEFT HEAVY AND RIGHT DOWN LIGHT
RIGHT HEAVY AND LEFT DOWN LIGHT
DOWN LIGHT AND HORIZONTAL HEAVY
DOWN HEAVY AND HORIZONTAL LIGHT
RIGHT LIGHT AND LEFT DOWN HEAVY
LEFT LIGHT AND RIGHT DOWN HEAVY
HEAVY DOWN AND HORIZONTAL
LIGHT UP AND HORIZONTAL
LEFT HEAVY AND RIGHT UP LIGHT
RIGHT HEAVY AND LEFT UP LIGHT
UP LIGHT AND HORIZONTAL HEAVY
UP HEAVY AND HORIZONTAL LIGHT
RIGHT LIGHT AND LEFT UP HEAVY
LEFT LIGHT AND RIGHT UP HEAVY
HEAVY UP AND HORIZONTAL
LIGHT VERTICAL AND HORIZONTAL
LEFT HEAVY AND RIGHT VERTICAL LIGHT
RIGHT HEAVY AND LEFT VERTICAL LIGHT
VERTICAL LIGHT AND HORIZONTAL HEAVY
UP HEAVY AND DOWN HORIZONTAL LIGHT
DOWN HEAVY AND UP HORIZONTAL LIGHT
VERTICAL HEAVY AND HORIZONTAL LIGHT
LEFT UP HEAVY AND RIGHT DOWN LIGHT
RIGHT UP HEAVY AND LEFT DOWN LIGHT
LEFT DOWN HEAVY AND RIGHT UP LIGHT
RIGHT DOWN HEAVY AND LEFT UP LIGHT
DOWN LIGHT AND UP HORIZONTAL HEAVY
UP LIGHT AND DOWN HORIZONTAL HEAVY
RIGHT LIGHT AND LEFT VERTICAL HEAVY
LEFT LIGHT AND RIGHT VERTICAL HEAVY
HEAVY VERTICAL AND HORIZONTAL
LIGHT DOUBLE DASH HORIZONTAL
HEAVY DOUBLE DASH HORIZONTAL
LIGHT DOUBLE DASH VERTICAL
HEAVY DOUBLE DASH VERTICAL
DOUBLE HORIZONTAL
DOUBLE VERTICAL
DOWN SINGLE AND RIGHT DOUBLE
DOWN DOUBLE AND RIGHT SINGLE
DOUBLE DOWN AND RIGHT
DOWN SINGLE AND LEFT DOUBLE
DOWN DOUBLE AND LEFT SINGLE
DOUBLE DOWN AND LEFT
UP SINGLE AND RIGHT DOUBLE
UP DOUBLE AND RIGHT SINGLE
DOUBLE UP AND RIGHT
UP SINGLE AND LEFT DOUBLE
UP DOUBLE AND LEFT SINGLE
DOUBLE UP AND LEFT
VERTICAL SINGLE AND RIGHT DOUBLE
VERTICAL DOUBLE AND RIGHT SINGLE
DOUBLE VERTICAL AND RIGHT
VERTICAL SINGLE AND LEFT DOUBLE
VERTICAL DOUBLE AND LEFT SINGLE
DOUBLE VERTICAL AND LEFT
DOWN SINGLE AND HORIZONTAL DOUBLE
DOWN DOUBLE AND HORIZONTAL SINGLE
DOUBLE DOWN AND HORIZONTAL
UP SINGLE AND HORIZONTAL DOUBLE
UP DOUBLE AND HORIZONTAL SINGLE
DOUBLE UP AND HORIZONTAL
VERTICAL SINGLE AND HORIZONTAL DOUBLE
VERTICAL DOUBLE AND HORIZONTAL SINGLE
DOUBLE VERTICAL AND HORIZONTAL
LIGHT ARC DOWN AND RIGHT
LIGHT ARC DOWN AND LEFT
LIGHT ARC UP AND LEFT
LIGHT ARC UP AND RIGHT
LIGHT DIAGONAL UPPER RIGHT TO LOWER LEFT
LIGHT DIAGONAL UPPER LEFT TO LOWER RIGHT
LIGHT DIAGONAL CROSS
LIGHT LEFT
LIGHT UP
LIGHT RIGHT
LIGHT DOWN
HEAVY LEFT
HEAVY UP
HEAVY RIGHT
HEAVY DOWN
LIGHT LEFT AND HEAVY RIGHT
LIGHT UP AND HEAVY DOWN
HEAVY LEFT AND LIGHT RIGHT
HEAVY UP AND LIGHT DOWN";

const FONT: &[u8] = include_bytes!("../src/testing/fonts/metrics-primary.ttf");
const SCALES: [u32; 4] = [1000, 1250, 1500, 2000];
/// Sizes of cells with even, odd and broken numbers.
const CELLS: [(f32, f32); 5] = [
    (8.0, 17.0),
    (7.0, 14.0),
    (9.0, 18.0),
    (8.4, 17.3),
    (21.0, 40.0),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Line {
    Light,
    Heavy,
    Double,
}

struct Named {
    ch: char,
    name: &'static str,
    /// To the left, up, to the right and down.
    arms: [Option<Line>; 4],
}

impl Named {
    fn is_dashed(&self) -> bool {
        self.name.contains("DASH")
    }

    fn is_straight(&self) -> bool {
        !self.name.contains("ARC") && !self.name.contains("DIAGONAL")
    }
}

/// Read a name such as "UP HEAVY AND RIGHT DOWN LIGHT".
fn characters() -> Vec<Named> {
    let read = |(index, name): (usize, &'static str)| {
        let mut arms = [None; 4];
        let mut line = None;
        let plain = ["DOUBLE DASH", "TRIPLE DASH", "QUADRUPLE DASH"]
            .iter()
            .fold(name.to_owned(), |name, dash| name.replace(dash, ""));
        let parts = if name.contains("DIAGONAL") {
            ""
        } else {
            &plain
        };
        for part in parts.split(" AND ") {
            for word in part.split_whitespace() {
                line = match word {
                    "LIGHT" | "SINGLE" => Some(Line::Light),
                    "HEAVY" => Some(Line::Heavy),
                    "DOUBLE" => Some(Line::Double),
                    _ => line,
                };
            }
            for word in part.split_whitespace() {
                let sides: &[usize] = match word {
                    "LEFT" => &[0],
                    "UP" => &[1],
                    "RIGHT" => &[2],
                    "DOWN" => &[3],
                    "HORIZONTAL" => &[0, 2],
                    "VERTICAL" => &[1, 3],
                    _ => &[],
                };
                for &side in sides {
                    arms[side] = line;
                }
            }
        }
        let ch = char::from_u32(0x2500 + index as u32).unwrap();
        Named { ch, name, arms }
    };
    let all: Vec<_> = NAMES.lines().enumerate().map(read).collect();
    assert_eq!(all.len(), 128);
    all
}

struct Picture {
    width: usize,
    height: usize,
    /// How much of the one translucent coat each pixel has, from 0 to 1. It is
    /// more where something was painted twice.
    ink: Vec<f32>,
}

impl Picture {
    fn at(&self, x: usize, y: usize) -> f32 {
        self.ink[y * self.width + x]
    }

    fn column(&self, x: usize) -> Vec<bool> {
        (0..self.height).map(|y| self.at(x, y) > 0.5).collect()
    }

    fn row(&self, y: usize) -> Vec<bool> {
        (0..self.width).map(|x| self.at(x, y) > 0.5).collect()
    }

    /// The outermost pixels to the left, at the top, to the right and below.
    fn sides(&self) -> [Vec<bool>; 4] {
        [
            self.column(0),
            self.row(0),
            self.column(self.width - 1),
            self.row(self.height - 1),
        ]
    }

    fn pieces(&self) -> usize {
        // A thin bend has soft edges.
        let mut left: Vec<bool> = self.ink.iter().map(|ink| *ink > 0.2).collect();
        let mut pieces = 0;
        while let Some(start) = left.iter().position(|ink| *ink) {
            pieces += 1;
            let mut open = vec![start];
            while let Some(at) = open.pop() {
                if !std::mem::take(&mut left[at]) {
                    continue;
                }
                let (x, y) = (at % self.width, at / self.width);
                for (dx, dy) in [(0, 1), (2, 1), (1, 0), (1, 2)] {
                    let (x, y) = (x + dx, y + dy);
                    if (1..=self.width).contains(&x) && (1..=self.height).contains(&y) {
                        open.push((y - 1) * self.width + x - 1);
                    }
                }
            }
        }
        pieces
    }
}

fn grid(rows: &[&str], change: impl Fn(TextGridCell) -> TextGridCell) -> TextGridBuffer {
    let blank = TextGridCell::blank(Color::BLACK.with_opacity(0.5), Color::WHITE);
    let mut grid = TextGridBuffer::new(rows[0].chars().count(), rows.len(), blank);
    for (row, text) in rows.iter().enumerate() {
        for (column, ch) in text.chars().enumerate() {
            let mut cell = blank;
            cell.ch = ch;
            grid.set_cell(column, row, change(cell));
        }
    }
    grid
}

fn object(grid: TextGridBuffer, cell: (f32, f32), font: Option<FontStack>) -> TextGridRenderObject {
    let width = (grid.columns() as f32 * cell.0).floor();
    let height = (grid.rows() as f32 * cell.1).floor();
    let color = Color::WHITE;
    let mut object =
        TextGridRenderObject::new(grid, cell.0, cell.1, 13.0, font, color, None, color);
    object.layout(LayoutConstraints::tight(width, height));
    object
}

/// A picture of the cells alone, on output pixels.
fn picture(rows: &[&str], cell: (f32, f32), scale: u32) -> Picture {
    set_current_scale_milli(scale);
    let object = object(grid(rows, |cell| cell), cell, None);
    let mut paint = PaintContext::new();
    object.paint(&mut paint, Point::ZERO);
    let is_text = |command: &PaintCommand| matches!(command, PaintCommand::DrawText { .. });
    assert!(!paint.commands().iter().any(is_text), "{rows:?}");
    let mut renderer = CpuPaintRenderer::new(object.size(), scale, Color::WHITE);
    renderer.execute(&paint);
    set_current_scale_milli(1000);
    let buffer = renderer.buffer();
    let pixels = |length: f32| (length * scale as f32 / 1000.0 + 0.51).floor() as usize;
    let (width, height) = (pixels(object.size().width), pixels(object.size().height));
    let mut ink = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let level = buffer.as_slice()[y * buffer.width() as usize + x] & 0xff;
            ink.push((255 - level) as f32 / 127.5);
        }
    }
    Picture { width, height, ink }
}

fn all_pictures() -> impl Iterator<Item = ((f32, f32), u32)> {
    CELLS
        .into_iter()
        .flat_map(|cell| SCALES.map(|scale| (cell, scale)))
}

/// The lengths of the lines and gaps between the first and the last ink.
fn runs(side: &[bool]) -> Vec<usize> {
    let ink = side.iter().position(|ink| *ink);
    let last = side.iter().rposition(|ink| *ink);
    let (Some(first), Some(last)) = (ink, last) else {
        return Vec::new();
    };
    (side[first..=last].chunk_by(|a, b| a == b))
        .map(<[bool]>::len)
        .collect()
}

#[test]
fn every_line_leaves_its_cell_as_its_name_says() {
    let all = characters();
    for (cell, scale) in all_pictures() {
        // What a line of each kind looks like at the four sides.
        let sample = |across: &str, upright: &str| {
            let (across, upright) = (
                picture(&[across], cell, scale),
                picture(&[upright], cell, scale),
            );
            [across.sides(), upright.sides()]
        };
        let samples = [sample("─", "│"), sample("━", "┃"), sample("═", "║")];
        let width = runs(&samples[0][0][0])[0];
        let side = (width / 2).max(1);
        for (sides, expected) in
            samples
                .iter()
                .zip([vec![width], vec![width + 2 * side], vec![width; 3]])
        {
            assert_eq!(runs(&sides[0][0]), expected, "{cell:?} {scale}");
            assert_eq!(runs(&sides[1][1]), expected, "{cell:?} {scale}");
        }
        // A light line is in the middle of a heavy one.
        for (direction, edge) in [(0, 0), (1, 1)] {
            let first = |line: usize| {
                let edge: &[bool] = &samples[line][direction][edge];
                edge.iter().position(|ink| *ink).unwrap()
            };
            assert_eq!(first(1) + side, first(0), "{cell:?} {scale}");
        }
        for named in &all {
            let picture = picture(&[named.ch.encode_utf8(&mut [0; 4])], cell, scale);
            let about = format!("{} {} {cell:?} {scale}", named.ch, named.name);
            assert!(picture.ink.iter().any(|ink| *ink > 0.5), "{about}");
            // One coat, also where lines meet.
            for &ink in &picture.ink {
                assert!(ink < 1.02, "{about}: painted twice");
                let is_whole = ink < 0.02 || ink > 0.98;
                assert!(is_whole || !named.is_straight(), "{about}: {ink}");
            }
            if named.name.contains("DIAGONAL") {
                continue;
            }
            let sides = picture.sides();
            for side in 0..4 {
                if named.is_dashed() && side >= 2 {
                    // The gap before the next dash.
                    assert!(runs(&sides[side]).is_empty(), "{about}");
                    continue;
                }
                match named.arms[side] {
                    Some(line) => {
                        let sample = &samples[line as usize][side % 2][side];
                        assert_eq!(&sides[side], sample, "{about}, side {side}");
                    }
                    None => assert!(runs(&sides[side]).is_empty(), "{about}, side {side}"),
                }
            }
            if !named.is_dashed() && !named.arms.contains(&Some(Line::Double)) {
                assert_eq!(picture.pieces(), 1, "{about}: the arms meet");
            }
        }
    }
}

#[test]
fn neighbours_join_without_a_gap_or_a_step() {
    let all = characters();
    for (cell, scale) in [
        ((8.0, 17.0), 1000),
        ((7.0, 14.0), 1500),
        ((8.4, 17.3), 1250),
    ] {
        let edge = |length: f32| (length.floor() * scale as f32 / 1000.0 + 0.51).floor() as usize;
        for first in &all {
            for second in &all {
                let faces = |side: usize| {
                    first.arms[side].is_some() && first.arms[side] == second.arms[(side + 2) % 4]
                };
                if first.is_dashed() {
                    continue;
                }
                let about = || format!("{}{} {cell:?} {scale}", first.ch, second.ch);
                if faces(2) {
                    let both = format!("{}{}", first.ch, second.ch);
                    let picture = picture(&[&both], cell, scale);
                    let at = edge(cell.0);
                    assert_eq!(picture.column(at - 1), picture.column(at), "{}", about());
                    assert!(!runs(&picture.column(at)).is_empty());
                    assert!(picture.ink.iter().all(|ink| *ink < 1.02), "{}", about());
                }
                if faces(3) {
                    let (first, second) = (first.ch.to_string(), second.ch.to_string());
                    let picture = picture(&[&first, &second], cell, scale);
                    let at = edge(cell.1);
                    assert_eq!(picture.row(at - 1), picture.row(at), "{}", about());
                    assert!(!runs(&picture.row(at)).is_empty());
                    assert!(picture.ink.iter().all(|ink| *ink < 1.02), "{}", about());
                }
            }
        }
    }
}

#[test]
fn a_box_is_closed_in_cells_of_any_size() {
    for (cell, scale) in all_pictures() {
        for rows in [
            ["┌──┬──┐", "│  │  │", "├──┼──┤", "└──┴──┘"],
            ["┏━━┳━━┓", "┃  ┃  ┃", "┣━━╋━━┫", "┗━━┻━━┛"],
            ["┎──┰──┒", "┃  ┃  ┃", "┠──╂──┨", "┖──┸──┚"],
        ] {
            let picture = picture(&rows, cell, scale);
            assert_eq!(picture.pieces(), 1, "{rows:?} {cell:?} {scale}");
            let whole = |ink: &f32| *ink < 0.02 || (0.98..1.02).contains(ink);
            assert!(picture.ink.iter().all(whole), "{rows:?} {cell:?} {scale}");
        }
    }
}

#[test]
fn blocks_fill_their_cells_once() {
    for (cell, scale) in all_pictures() {
        let full = picture(&["███", "███"], cell, scale);
        let coat = |ink: &f32| (0.98..1.02).contains(ink);
        assert!(full.ink.iter().all(coat), "{cell:?} {scale}");
        let halves = picture(&["▚▞▚", "▞▚▞"], cell, scale);
        assert!(halves.ink.iter().all(|ink| *ink < 1.02));
        for code in 0x2580..0x25a0 {
            let text = char::from_u32(code).unwrap().to_string();
            let picture = picture(&[&text], cell, scale);
            assert!(picture.ink.iter().any(|ink| *ink > 0.02), "{text}");
        }
    }
}

/// The font and the place of each text.
fn letters(object: &TextGridRenderObject) -> Vec<(f32, String, String, Option<usize>)> {
    let mut paint = PaintContext::new();
    object.paint(&mut paint, Point::ZERO);
    let letter = |command: &PaintCommand| match command {
        PaintCommand::DrawText {
            position,
            text,
            font_stack,
            ..
        } => {
            let font = font_stack.as_deref();
            let id = font.map(FontStack::cache_id);
            Some((position.x, text.clone(), format!("{font:?}"), id))
        }
        _ => None,
    };
    paint.commands().iter().filter_map(letter).collect()
}

#[test]
fn letters_are_monospaced_and_begin_at_their_cells() {
    set_default_font(FONT).unwrap();
    let cells = |cell: TextGridCell| cell.bold(cell.ch == 'M');
    let found = letters(&object(grid(&["il─M"], cells), (8.0, 17.0), None));
    let places: Vec<_> = found.iter().map(|(x, text, ..)| (*x, &**text)).collect();
    assert_eq!(places, [(0.0, "i"), (8.0, "l"), (24.0, "M")]);
    for (_, text, font, _) in &found {
        assert!(font.contains("monospaced: true"), "{text}: {font}");
        assert_eq!(font.contains("weight: Bold"), text == "M", "{font}");
    }
    // Another repaint makes no other fonts.
    let again = letters(&object(grid(&["il─M"], cells), (8.0, 17.0), None));
    let ids = |letters: &[(f32, String, String, Option<usize>)]| -> Vec<_> {
        letters.iter().map(|letter| letter.3).collect()
    };
    assert_eq!(ids(&again), ids(&found));

    // A stack of the application's own may have no bold face.
    let own = FontStack::new(FONT).unwrap();
    let id = Some(own.cache_id());
    let found = letters(&object(grid(&["iM"], cells), (8.0, 17.0), Some(own)));
    let mut places: Vec<_> = found.iter().map(|(x, .., font)| (*x, *font)).collect();
    places.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(places, [(0.0, id), (8.0, id), (9.0, id)]);
}

#[test]
#[allow(deprecated)]
fn a_buffer_shows_the_same_as_the_paint_commands() {
    for scale in SCALES {
        set_current_scale_milli(scale);
        let mut object = object(grid(&["a┌┬╮", "b╞╬╳"], |cell| cell), (8.0, 17.0), None);
        object.render();
        let mut paint = PaintContext::new();
        object.paint(&mut paint, Point::ZERO);
        let mut renderer = CpuPaintRenderer::new(object.size(), scale, Color::CLEAR);
        renderer.execute(&paint);
        set_current_scale_milli(1000);
        assert_eq!(
            object.get_buffer().unwrap().as_slice(),
            renderer.buffer().as_slice()
        );
    }
}
