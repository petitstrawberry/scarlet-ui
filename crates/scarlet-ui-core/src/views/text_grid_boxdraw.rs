//! Built-in box-drawing and block-element rendering for text grids.

use crate::color::Color;
use crate::geometry::{Point, Rect, Size};
use crate::renderer::PaintContext;

/// The place of a cell in output pixels. The next cell begins where it ends.
#[derive(Clone, Copy)]
pub(crate) struct CellPixels {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    /// How thick light lines are, which is the same for the whole grid.
    pub stroke: i32,
    /// Output pixels per logical pixel.
    pub scale: f32,
}

/// The first of the box-drawing characters.
const FIRST: u32 = 0x2500;

const NONE: u8 = b'.';
const LIGHT: u8 = b'1';
const HEAVY: u8 = b'2';
const DOUBLE: u8 = b'=';

/// The lines from the middle of U+2500 to U+257F to the left, up, to the right
/// and down, after their Unicode names. A larger byte is a wider line. Dashes,
/// rounded corners and diagonals are told apart by their code.
#[rustfmt::skip]
const ARMS: [[u8; 4]; 128] = [
    /* 2500 */ *b"1.1.", *b"2.2.", *b".1.1", *b".2.2", *b"1.1.", *b"2.2.", *b".1.1", *b".2.2",
    /* 2508 */ *b"1.1.", *b"2.2.", *b".1.1", *b".2.2", *b"..11", *b"..21", *b"..12", *b"..22",
    /* 2510 */ *b"1..1", *b"2..1", *b"1..2", *b"2..2", *b".11.", *b".12.", *b".21.", *b".22.",
    /* 2518 */ *b"11..", *b"21..", *b"12..", *b"22..", *b".111", *b".121", *b".211", *b".112",
    /* 2520 */ *b".212", *b".221", *b".122", *b".222", *b"11.1", *b"21.1", *b"12.1", *b"11.2",
    /* 2528 */ *b"12.2", *b"22.1", *b"21.2", *b"22.2", *b"1.11", *b"2.11", *b"1.21", *b"2.21",
    /* 2530 */ *b"1.12", *b"2.12", *b"1.22", *b"2.22", *b"111.", *b"211.", *b"112.", *b"212.",
    /* 2538 */ *b"121.", *b"221.", *b"122.", *b"222.", *b"1111", *b"2111", *b"1121", *b"2121",
    /* 2540 */ *b"1211", *b"1112", *b"1212", *b"2211", *b"1221", *b"2112", *b"1122", *b"2221",
    /* 2548 */ *b"2122", *b"2212", *b"1222", *b"2222", *b"1.1.", *b"2.2.", *b".1.1", *b".2.2",
    /* 2550 */ *b"=.=.", *b".=.=", *b"..=1", *b"..1=", *b"..==", *b"=..1", *b"1..=", *b"=..=",
    /* 2558 */ *b".1=.", *b".=1.", *b".==.", *b"=1..", *b"1=..", *b"==..", *b".1=1", *b".=1=",
    /* 2560 */ *b".===", *b"=1.1", *b"1=.=", *b"==.=", *b"=.=1", *b"1.1=", *b"=.==", *b"=1=.",
    /* 2568 */ *b"1=1.", *b"===.", *b"=1=1", *b"1=1=", *b"====", *b"..11", *b"1..1", *b"11..",
    /* 2570 */ *b".11.", *b"....", *b"....", *b"....", *b"1...", *b".1..", *b"..1.", *b"...1",
    /* 2578 */ *b"2...", *b".2..", *b"..2.", *b"...2", *b"1.2.", *b".1.2", *b"2.1.", *b".2.1",
];

struct Pen<'p, 'a> {
    ctx: &'p mut PaintContext<'a>,
    scale: f32,
    color: Color,
}

impl Pen<'_, '_> {
    /// The rectangle from one corner to the other, which are in output pixels.
    fn logical(&self, left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        let [x, y, width, height] =
            [left, top, right - left, bottom - top].map(|value| value as f32 / self.scale);
        Rect::new(Point::new(x, y), Size::new(width, height))
    }

    fn rect(&mut self, left: i32, top: i32, right: i32, bottom: i32) {
        if left < right && top < bottom {
            let rect = self.logical(left, top, right, bottom);
            self.ctx.fill_rect(rect, self.color);
        }
    }

    /// Fill a rectangle given along the line and across it.
    fn piece(&mut self, upright: bool, along: (i32, i32), across: (i32, i32)) {
        if upright {
            self.rect(across.0, along.0, across.1, along.1);
        } else {
            self.rect(along.0, across.0, along.1, across.1);
        }
    }

    fn path(&mut self, mut points: alloc::vec::Vec<Point>) {
        for point in &mut points {
            *point = Point::new(point.x / self.scale, point.y / self.scale);
        }
        self.ctx.fill_path(points, self.color);
    }
}

/// The pixels that a line covers across its direction. Wider lines lie around
/// the light one, so that lines of any width meet in the middle of the cell.
fn band(from: i32, to: i32, stroke: i32, line: u8) -> (i32, i32) {
    let start = from + (to - from - stroke) / 2;
    if line == HEAVY {
        // As much on both sides, or the two would not be in line.
        let side = (stroke / 2).max(1);
        (start - side, start + stroke + side)
    } else {
        (start, start + stroke)
    }
}

/// The two lines of a double one, with the light one's place between them.
fn rails(from: i32, to: i32, stroke: i32) -> [(i32, i32); 2] {
    let (start, end) = band(from, to, stroke, LIGHT);
    [(start - stroke, start), (end, end + stroke)]
}

/// Light and heavy lines. No pixel is painted twice, for translucent colors.
fn paint_single(pen: &mut Pen, cell: CellPixels, [left, up, right, down]: [u8; 4]) {
    let columns = |line| band(cell.left, cell.right, cell.stroke, line);
    let rows = |line| band(cell.top, cell.bottom, cell.stroke, line);
    // The wider horizontal line covers the place where all of them meet.
    let (near, far) = columns(up.max(down));
    let (top, bottom) = rows(left.max(right));
    if left == right {
        if left != NONE {
            pen.rect(cell.left, top, cell.right, bottom);
        }
    } else {
        let end = if left > right { far } else { near };
        for (line, from, to) in [(left, cell.left, end), (right, end, cell.right)] {
            if line != NONE {
                let (top, bottom) = rows(line);
                pen.rect(from, top, to, bottom);
            }
        }
    }
    if left.max(right) != NONE {
        for (line, from, to) in [(up, cell.top, top), (down, bottom, cell.bottom)] {
            if line != NONE {
                let (near, far) = columns(line);
                pen.rect(near, from, far, to);
            }
        }
    } else if up == down {
        pen.rect(near, cell.top, far, cell.bottom);
    } else {
        let end = if up > down { bottom } else { top };
        for (line, from, to) in [(up, cell.top, end), (down, end, cell.bottom)] {
            if line != NONE {
                let (near, far) = columns(line);
                pen.rect(near, from, far, to);
            }
        }
    }
}

/// Double lines alone or with others, which are open between their two rails.
fn paint_double(pen: &mut Pen, cell: CellPixels, [left, up, right, down]: [u8; 4]) {
    let [has_left, has_up, has_right, has_down] = [left, up, right, down].map(|line| line != NONE);
    let columns = rails(cell.left, cell.right, cell.stroke);
    let rows = rails(cell.top, cell.bottom, cell.stroke);
    let (across, along) = (left.max(right), up.max(down));
    if across != LIGHT && along != LIGHT {
        for (row, is_open) in rows.into_iter().zip([has_up, has_down]) {
            if is_open {
                if has_left {
                    pen.rect(cell.left, row.0, columns[0].1, row.1);
                }
                if has_right {
                    pen.rect(columns[1].0, row.0, cell.right, row.1);
                }
            } else {
                let from = if has_left { cell.left } else { columns[0].0 };
                let to = if has_right { cell.right } else { columns[1].1 };
                pen.rect(from, row.0, to, row.1);
            }
        }
        for (column, is_open) in columns.into_iter().zip([has_left, has_right]) {
            if is_open {
                if has_up {
                    pen.rect(column.0, cell.top, column.1, rows[0].0);
                }
                if has_down {
                    pen.rect(column.0, rows[1].1, column.1, cell.bottom);
                }
            } else {
                let from = if has_up { cell.top } else { rows[0].1 };
                let to = if has_down { cell.bottom } else { rows[1].0 };
                pen.rect(column.0, from, column.1, to);
            }
        }
        return;
    }
    // A double line and a single one across it.
    let upright = along == DOUBLE;
    let horizontal = ([cell.left, cell.right], [has_left, has_right], columns);
    let vertical = ([cell.top, cell.bottom], [has_up, has_down], rows);
    let (double, single) = if upright {
        (vertical, horizontal)
    } else {
        (horizontal, vertical)
    };
    let ([start, end], double_goes, crossed) = double;
    let middle = (crossed[0].1, crossed[1].0);
    let start = if double_goes[0] { start } else { middle.0 };
    let end = if double_goes[1] { end } else { middle.1 };
    let ([from, to], single_goes, [first, second]) = single;
    pen.piece(upright, (start, end), first);
    pen.piece(upright, (start, end), second);
    if single_goes[0] {
        pen.piece(!upright, (from, first.0), middle);
    }
    // A single line that ends here stops at the first rail that it meets, if
    // the double one goes on to both sides.
    if single_goes == [true; 2] || double_goes != [true; 2] {
        pen.piece(!upright, (first.1, second.0), middle);
    }
    if single_goes[1] {
        pen.piece(!upright, (second.1, to), middle);
    }
}

/// A line of dashes. Each begins with ink and ends with a gap, so that the
/// pattern goes on in the next cell.
fn paint_dashes(pen: &mut Pen, cell: CellPixels, arms: [u8; 4], count: i32) {
    let upright = arms[1] != NONE;
    let (from, to, across) = if upright {
        let across = band(cell.left, cell.right, cell.stroke, arms[1]);
        (cell.top, cell.bottom, across)
    } else {
        let across = band(cell.top, cell.bottom, cell.stroke, arms[0]);
        (cell.left, cell.right, across)
    };
    for index in 0..count {
        let start = from + (to - from) * index / count;
        let end = from + (to - from) * (index + 1) / count;
        let gap = ((end - start + 1) / 3).max(1);
        pen.piece(
            upright,
            (start, (end - gap).max(start + 1).min(end)),
            across,
        );
    }
}

/// The bend is one corner of a rounded frame, cut out of it. The ends are
/// rectangles, as other lines are, and so are on the same pixels as those.
fn paint_rounded_corner(pen: &mut Pen, cell: CellPixels, [left, up, ..]: [u8; 4]) {
    let columns = band(cell.left, cell.right, cell.stroke, LIGHT);
    let rows = band(cell.top, cell.bottom, cell.stroke, LIGHT);
    // The same for all four corners.
    let radius = (columns.0 - cell.left)
        .min(cell.right - columns.1)
        .min(rows.0 - cell.top)
        .min(cell.bottom - rows.1)
        .max(0)
        + cell.stroke;
    // The frame reaches far enough to have its other corners elsewhere.
    let size = 3 * radius;
    let (x, frame_x) = if left == NONE {
        let bend = columns.0 + radius;
        pen.rect(bend, rows.0, cell.right, rows.1);
        ((columns.0, bend), columns.0)
    } else {
        let bend = columns.1 - radius;
        pen.rect(cell.left, rows.0, bend, rows.1);
        ((bend, columns.1), columns.1 - size)
    };
    let (y, frame_y) = if up == NONE {
        let bend = rows.0 + radius;
        pen.rect(columns.0, bend, columns.1, cell.bottom);
        ((rows.0, bend), rows.0)
    } else {
        let bend = rows.1 - radius;
        pen.rect(columns.0, cell.top, columns.1, bend);
        ((bend, rows.1), rows.1 - size)
    };
    let bend = pen.logical(x.0, y.0, x.1, y.1);
    let frame = pen.logical(frame_x, frame_y, frame_x + size, frame_y + size);
    let [radius, stroke] = [radius, cell.stroke].map(|length| length as f32 / pen.scale);
    pen.ctx.push_clip(bend);
    pen.ctx
        .stroke_rounded_rect(frame, radius, stroke, pen.color);
    pen.ctx.pop_clip();
}

/// Lines from corner to corner. They are cut across at the very corner, where
/// that of the next cell goes on.
fn paint_diagonals(pen: &mut Pen, cell: CellPixels, rising: bool, falling: bool) {
    let [left, top, right, bottom] =
        [cell.left, cell.top, cell.right, cell.bottom].map(|edge| edge as f32);
    let (width, height) = (right - left, bottom - top);
    let length = libm::sqrtf(width * width + height * height);
    let half = cell.stroke as f32 / 2.0;
    let (x, y) = (half * height / length, half * width / length);
    let point = Point::new;
    let points = if rising && falling {
        // Where the edges of the two lines cross.
        let (dx, dy) = (half * length / height, half * length / width);
        let (middle, center) = ((left + right) / 2.0, (top + bottom) / 2.0);
        alloc::vec![
            point(left + x, top - y),
            point(middle, center - dy),
            point(right - x, top - y),
            point(right + x, top + y),
            point(middle + dx, center),
            point(right + x, bottom - y),
            point(right - x, bottom + y),
            point(middle, center + dy),
            point(left + x, bottom + y),
            point(left - x, bottom - y),
            point(middle - dx, center),
            point(left - x, top + y),
        ]
    } else if falling {
        alloc::vec![
            point(left + x, top - y),
            point(right + x, bottom - y),
            point(right - x, bottom + y),
            point(left - x, top + y),
        ]
    } else {
        alloc::vec![
            point(right - x, top - y),
            point(right + x, top + y),
            point(left + x, bottom + y),
            point(left - x, bottom - y),
        ]
    };
    pen.path(points);
}

fn paint_block(pen: &mut Pen, cell: CellPixels, ch: char) {
    let CellPixels {
        left,
        top,
        right,
        bottom,
        ..
    } = cell;
    let (width, height) = (right - left, bottom - top);
    let (middle, center) = (left + width / 2, top + height / 2);
    let code = ch as i32;
    match ch {
        '▀' => pen.rect(left, top, right, center),
        '▁'..='█' => {
            let fill = (height * (code - 0x2580) / 8).max(1);
            pen.rect(left, bottom - fill, right, bottom);
        }
        '▉'..='▏' => {
            let fill = (width * (0x2590 - code) / 8).max(1);
            pen.rect(left, top, left + fill, bottom);
        }
        '▐' => pen.rect(middle, top, right, bottom),
        '░' | '▒' | '▓' => {
            pen.color = dim(pen.color, (code - 0x2590) as f32 * 0.25);
            pen.rect(left, top, right, bottom);
        }
        '▔' => pen.rect(left, top, right, top + (height / 8).max(1)),
        '▕' => pen.rect(right - (width / 8).max(1), top, right, bottom),
        '▖'..='▟' => {
            // Upper left, upper right, lower left and lower right.
            let quarters: u8 = match ch {
                '▖' => 0b0010,
                '▗' => 0b0001,
                '▘' => 0b1000,
                '▙' => 0b1011,
                '▚' => 0b1001,
                '▛' => 0b1110,
                '▜' => 0b1101,
                '▝' => 0b0100,
                '▞' => 0b0110,
                _ => 0b0111,
            };
            for (bit, x, y) in [
                (0b1000, (left, middle), (top, center)),
                (0b0100, (middle, right), (top, center)),
                (0b0010, (left, middle), (center, bottom)),
                (0b0001, (middle, right), (center, bottom)),
            ] {
                if quarters & bit != 0 {
                    pen.rect(x.0, y.0, x.1, y.1);
                }
            }
        }
        _ => {}
    }
}

fn dim(color: Color, factor: f32) -> Color {
    Color::rgba_f32(
        color.r * factor,
        color.g * factor,
        color.b * factor,
        color.a,
    )
}

/// Whether [`paint_box_drawing_char`] draws the character, without any font.
pub(crate) fn is_drawn(ch: char) -> bool {
    matches!(ch, '\u{2500}'..='\u{259f}')
}

/// Emit fill paint commands for box-drawing and block-element characters.
pub(crate) fn paint_box_drawing_char(
    ctx: &mut PaintContext,
    cell: CellPixels,
    ch: char,
    color: Color,
) {
    let pen = &mut Pen {
        ctx,
        scale: cell.scale,
        color,
    };
    let index = (ch as u32).wrapping_sub(FIRST) as usize;
    let Some(&arms) = ARMS.get(index) else {
        return paint_block(pen, cell, ch);
    };
    match ch {
        '┄'..='┇' => paint_dashes(pen, cell, arms, 3),
        '┈'..='┋' => paint_dashes(pen, cell, arms, 4),
        '╌'..='╏' => paint_dashes(pen, cell, arms, 2),
        '╭'..='╰' => paint_rounded_corner(pen, cell, arms),
        '╱'..='╳' => paint_diagonals(pen, cell, ch != '╲', ch != '╱'),
        _ if arms.contains(&DOUBLE) => paint_double(pen, cell, arms),
        _ => paint_single(pen, cell, arms),
    }
}
