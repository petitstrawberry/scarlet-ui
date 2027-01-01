//! TextGrid View - fixed-cell text rendering for terminal-like surfaces.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;

use crate::buffer::Buffer;
use crate::color::Color;
use crate::element::{
    Element, RenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::geometry::{Point, Rect, Size};
use crate::graphics::{self, FontStack, FontVariant, FontWeight};
use crate::renderer::PaintContext;
use crate::state::State;
use crate::view::View;

use super::text_grid_boxdraw::{self, CellPixels};

#[cfg(test)]
#[path = "text_grid_tests.rs"]
mod tests;

/// A single fixed-cell text grid cell.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct TextGridCell {
    /// Character drawn in the cell.
    pub ch: char,
    /// Foreground text color.
    pub foreground: Color,
    /// Cell background color.
    pub background: Color,
    /// Whether the cell should be drawn in bold style.
    pub bold: bool,
    /// Whether the foreground should be rendered with faint intensity.
    pub faint: bool,
    /// Whether the cell should be rendered in italic style.
    pub italic: bool,
    /// Whether the cell should draw an underline.
    pub underline: bool,
    /// Optional underline color override.
    pub underline_color: Option<Color>,
    /// Optional underline thickness override in pixels.
    pub underline_thickness: u8,
    /// Whether foreground and background should be swapped.
    pub inverse: bool,
    /// Whether the cell should draw a strike-through line.
    pub strikethrough: bool,
}

impl TextGridCell {
    /// Create a text cell with explicit colors.
    ///
    /// # Arguments
    ///
    /// * `ch` - Character to render.
    /// * `foreground` - Foreground text color.
    /// * `background` - Background cell color.
    ///
    /// # Returns
    ///
    /// A new [`TextGridCell`].
    pub const fn new(ch: char, foreground: Color, background: Color) -> Self {
        Self {
            ch,
            foreground,
            background,
            bold: false,
            faint: false,
            italic: false,
            underline: false,
            underline_color: None,
            underline_thickness: 0,
            inverse: false,
            strikethrough: false,
        }
    }

    /// Create a blank cell with explicit colors.
    ///
    /// # Arguments
    ///
    /// * `foreground` - Foreground text color.
    /// * `background` - Background cell color.
    ///
    /// # Returns
    ///
    /// A blank [`TextGridCell`].
    pub const fn blank(foreground: Color, background: Color) -> Self {
        Self::new(' ', foreground, background)
    }

    /// Set the color of the character.
    pub const fn foreground(mut self, foreground: Color) -> Self {
        self.foreground = foreground;
        self
    }

    /// Set the color of the cell.
    pub const fn background(mut self, background: Color) -> Self {
        self.background = background;
        self
    }

    /// Set whether the character is bold.
    pub const fn bold(mut self, bold: bool) -> Self {
        self.bold = bold;
        self
    }

    /// Set whether the character is faint.
    pub const fn faint(mut self, faint: bool) -> Self {
        self.faint = faint;
        self
    }

    /// Set whether the character is italic.
    pub const fn italic(mut self, italic: bool) -> Self {
        self.italic = italic;
        self
    }

    /// Set whether the cell has an underline.
    pub const fn underline(mut self, underline: bool) -> Self {
        self.underline = underline;
        self
    }

    /// Set the color of the underline. `None` takes that of the character.
    pub const fn underline_color(mut self, underline_color: Option<Color>) -> Self {
        self.underline_color = underline_color;
        self
    }

    /// Set the least thickness of the underline in pixels.
    pub const fn underline_thickness(mut self, underline_thickness: u8) -> Self {
        self.underline_thickness = underline_thickness;
        self
    }

    /// Set whether the two colors are swapped.
    pub const fn inverse(mut self, inverse: bool) -> Self {
        self.inverse = inverse;
        self
    }

    /// Set whether the character is struck through.
    pub const fn strikethrough(mut self, strikethrough: bool) -> Self {
        self.strikethrough = strikethrough;
        self
    }
}

impl Default for TextGridCell {
    fn default() -> Self {
        Self::blank(Color::WHITE, Color::BLACK)
    }
}

fn dim_color(color: Color) -> Color {
    Color::rgba_f32(color.r * 0.55, color.g * 0.55, color.b * 0.55, color.a)
}

fn font_stack_id(font_stack: Option<&FontStack>) -> Option<usize> {
    font_stack.map(FontStack::cache_id)
}

/// Return the fixed-grid cell width for a Unicode scalar value.
///
/// This follows the terminal convention that East Asian wide/fullwidth glyphs
/// occupy two cells. Combining marks are intentionally left as one cell for now
/// because `TextGridBuffer` stores one scalar per cell and has no grapheme
/// clustering layer yet.
///
/// # Arguments
///
/// * `ch` - Character to classify.
///
/// # Returns
///
/// Number of fixed grid cells occupied by `ch`.
pub fn text_grid_cell_width(ch: char) -> usize {
    let code = ch as u32;
    if matches!(
        code,
        0x1100..=0x115f
            | 0x2329..=0x232a
            | 0x2e80..=0xa4cf
            | 0xac00..=0xd7a3
            | 0xf900..=0xfaff
            | 0xfe10..=0xfe19
            | 0xfe30..=0xfe6f
            | 0xff00..=0xff60
            | 0xffe0..=0xffe6
            | 0x20000..=0x3fffd
    ) {
        2
    } else {
        1
    }
}

/// Fixed-size text grid contents.
#[derive(Clone, Debug, PartialEq)]
pub struct TextGridBuffer {
    columns: usize,
    rows: usize,
    cells: Vec<TextGridCell>,
}

impl TextGridBuffer {
    /// Create a text grid buffer.
    ///
    /// # Arguments
    ///
    /// * `columns` - Number of columns.
    /// * `rows` - Number of rows.
    /// * `default_cell` - Initial value for all cells.
    ///
    /// # Returns
    ///
    /// A new [`TextGridBuffer`].
    pub fn new(columns: usize, rows: usize, default_cell: TextGridCell) -> Self {
        let len = columns.saturating_mul(rows);
        Self {
            columns,
            rows,
            cells: alloc::vec![default_cell; len],
        }
    }

    /// Return the number of columns.
    ///
    /// # Returns
    ///
    /// Column count.
    pub fn columns(&self) -> usize {
        self.columns
    }

    /// Return the number of rows.
    ///
    /// # Returns
    ///
    /// Row count.
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Return the cell slice in row-major order.
    ///
    /// # Returns
    ///
    /// Borrowed row-major cells.
    pub fn cells(&self) -> &[TextGridCell] {
        &self.cells
    }

    /// Return a mutable cell slice in row-major order.
    ///
    /// # Returns
    ///
    /// Mutable row-major cells.
    pub fn cells_mut(&mut self) -> &mut [TextGridCell] {
        &mut self.cells
    }

    /// Return a cell by position.
    ///
    /// # Arguments
    ///
    /// * `column` - Cell column.
    /// * `row` - Cell row.
    ///
    /// # Returns
    ///
    /// The cell if the position is inside the grid.
    pub fn cell(&self, column: usize, row: usize) -> Option<TextGridCell> {
        self.index(column, row)
            .and_then(|index| self.cells.get(index).copied())
    }

    /// Set a cell by position.
    ///
    /// # Arguments
    ///
    /// * `column` - Cell column.
    /// * `row` - Cell row.
    /// * `cell` - New cell value.
    ///
    /// # Returns
    ///
    /// `true` when the position was inside the grid.
    pub fn set_cell(&mut self, column: usize, row: usize, cell: TextGridCell) -> bool {
        let Some(index) = self.index(column, row) else {
            return false;
        };
        if let Some(slot) = self.cells.get_mut(index) {
            *slot = cell;
            true
        } else {
            false
        }
    }

    /// Fill all cells with a value.
    ///
    /// # Arguments
    ///
    /// * `cell` - New value for every cell.
    pub fn clear(&mut self, cell: TextGridCell) {
        self.cells.fill(cell);
    }

    /// Resize the grid while preserving cells that still fit.
    ///
    /// # Arguments
    ///
    /// * `columns` - New column count.
    /// * `rows` - New row count.
    /// * `default_cell` - Fill value for newly-created cells.
    pub fn resize(&mut self, columns: usize, rows: usize, default_cell: TextGridCell) {
        if self.columns == columns && self.rows == rows {
            return;
        }

        let mut new_cells = alloc::vec![default_cell; columns.saturating_mul(rows)];
        let copy_columns = self.columns.min(columns);
        let copy_rows = self.rows.min(rows);
        for row in 0..copy_rows {
            let old_start = row.saturating_mul(self.columns);
            let new_start = row.saturating_mul(columns);
            new_cells[new_start..new_start + copy_columns]
                .copy_from_slice(&self.cells[old_start..old_start + copy_columns]);
        }

        self.columns = columns;
        self.rows = rows;
        self.cells = new_cells;
    }

    /// Write text into a row starting at a column.
    ///
    /// # Arguments
    ///
    /// * `column` - Starting column.
    /// * `row` - Target row.
    /// * `text` - Text to write.
    /// * `foreground` - Foreground color.
    /// * `background` - Background color.
    pub fn write_text(
        &mut self,
        column: usize,
        row: usize,
        text: &str,
        foreground: Color,
        background: Color,
    ) {
        let mut target_column = column;
        for ch in text.chars() {
            let width = text_grid_cell_width(ch);
            if target_column >= self.columns {
                break;
            }
            if width == 2 && target_column + 1 >= self.columns {
                break;
            }

            let _ = self.set_cell(
                target_column,
                row,
                TextGridCell::new(ch, foreground, background),
            );
            if width == 2 {
                let _ = self.set_cell(
                    target_column + 1,
                    row,
                    TextGridCell::new('\0', foreground, background),
                );
            }
            target_column = target_column.saturating_add(width);
        }
    }

    fn index(&self, column: usize, row: usize) -> Option<usize> {
        if column < self.columns && row < self.rows {
            Some(row.saturating_mul(self.columns).saturating_add(column))
        } else {
            None
        }
    }
}

impl Default for TextGridBuffer {
    fn default() -> Self {
        Self::new(80, 24, TextGridCell::default())
    }
}

/// Text-grid cursor position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextGridCursor {
    /// Cursor column.
    pub column: usize,
    /// Cursor row.
    pub row: usize,
    /// Whether the cursor is visible.
    pub visible: bool,
}

impl TextGridCursor {
    /// Create a visible cursor position.
    ///
    /// # Arguments
    ///
    /// * `column` - Cursor column.
    /// * `row` - Cursor row.
    ///
    /// # Returns
    ///
    /// A visible cursor.
    pub const fn new(column: usize, row: usize) -> Self {
        Self {
            column,
            row,
            visible: true,
        }
    }

    /// Set whether the cursor is visible.
    pub const fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }
}

/// Fixed-cell text grid view.
///
/// Each character begins at the left edge of its cell, and what is wider or
/// narrower than the cell stays as it is. Choose a cell as wide as the letters
/// of the font. Box-drawing characters and block elements are drawn without a
/// font and fill their cells, so that they join.
#[derive(Clone)]
pub struct TextGrid {
    buffer: State<TextGridBuffer>,
    cell_width: f32,
    cell_height: f32,
    font_size: f32,
    font_stack: Option<Arc<FontStack>>,
    background_color: Color,
    cursor: Option<TextGridCursor>,
    cursor_color: Color,
}

impl TextGrid {
    /// Create a text grid from state.
    ///
    /// # Arguments
    ///
    /// * `buffer` - Reactive grid contents.
    ///
    /// # Returns
    ///
    /// A new [`TextGrid`].
    pub fn new(buffer: State<TextGridBuffer>) -> Self {
        Self {
            buffer,
            cell_width: 9.0,
            cell_height: 18.0,
            font_size: 16.0,
            font_stack: None,
            background_color: Color::BLACK,
            cursor: None,
            cursor_color: Color::rgba_f32(1.0, 1.0, 1.0, 0.65),
        }
    }

    /// Set fixed cell metrics in pixels.
    ///
    /// # Arguments
    ///
    /// * `width` - Cell width.
    /// * `height` - Cell height.
    ///
    /// # Returns
    ///
    /// Updated view.
    pub fn cell_size(mut self, width: f32, height: f32) -> Self {
        self.cell_width = width.max(1.0);
        self.cell_height = height.max(1.0);
        self
    }

    /// Set font size in pixels.
    ///
    /// # Arguments
    ///
    /// * `font_size` - Font size in pixels.
    ///
    /// # Returns
    ///
    /// Updated view.
    pub fn font_size(mut self, font_size: f32) -> Self {
        self.font_size = font_size.max(1.0);
        self
    }

    /// Set a view-local font stack.
    ///
    /// When unset, [`TextGrid`] uses the monospaced variant of the default font,
    /// with its bold weight for bold cells. Bold cells of a stack set here are
    /// painted twice, one pixel apart.
    ///
    /// An application that brings its own fonts, as in a browser, has to bring a
    /// monospaced one too, with
    /// [`set_default_font_variant`](crate::graphics::set_default_font_variant).
    /// Otherwise the letters are those of its ordinary font.
    ///
    /// # Arguments
    ///
    /// * `font_stack` - Font stack to use for this grid.
    ///
    /// # Returns
    ///
    /// Updated view.
    pub fn font_stack(mut self, font_stack: FontStack) -> Self {
        self.font_stack = Some(Arc::new(font_stack));
        self
    }

    /// Set the view background color.
    ///
    /// This color is painted across the full text-grid view before cell
    /// backgrounds and glyphs are rendered.
    ///
    /// # Arguments
    ///
    /// * `color` - Background color for the whole view.
    ///
    /// # Returns
    ///
    /// Updated view.
    pub fn background_color(mut self, color: Color) -> Self {
        self.background_color = color;
        self
    }

    /// Set cursor position.
    ///
    /// # Arguments
    ///
    /// * `cursor` - Cursor position, or `None` to hide it.
    ///
    /// # Returns
    ///
    /// Updated view.
    pub fn cursor(mut self, cursor: Option<TextGridCursor>) -> Self {
        self.cursor = cursor;
        self
    }

    /// Set cursor color.
    ///
    /// # Arguments
    ///
    /// * `color` - Cursor overlay color.
    ///
    /// # Returns
    ///
    /// Updated view.
    pub fn cursor_color(mut self, color: Color) -> Self {
        self.cursor_color = color;
        self
    }

    /// Return the backing grid state.
    ///
    /// # Returns
    ///
    /// Borrowed grid state.
    pub fn buffer(&self) -> &State<TextGridBuffer> {
        &self.buffer
    }
}

impl View for TextGrid {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::new(
            self.clone(),
            TextGridRenderObject::new(
                self.buffer.get(),
                self.cell_width,
                self.cell_height,
                self.font_size,
                self.font_stack.as_deref().cloned(),
                self.background_color,
                self.cursor,
                self.cursor_color,
            ),
        ))
    }

    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        alloc::vec![&self.buffer]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Render object for [`TextGrid`].
pub struct TextGridRenderObject {
    grid: TextGridBuffer,
    cell_width: f32,
    cell_height: f32,
    font_size: f32,
    font_stack: Option<Arc<FontStack>>,
    /// The default font for plain and for bold cells, without a `font_stack`.
    default_fonts: [Option<Arc<FontStack>>; 2],
    /// The revision of the default font that `default_fonts` were made from.
    font_revision: Option<usize>,
    background_color: Color,
    cursor: Option<TextGridCursor>,
    cursor_color: Color,
    size: Size,
    buffer: Option<Buffer>,
}

/// What is the same for the characters of all cells in one paint.
#[derive(Clone, Copy)]
struct CellMetrics {
    text_top: f32,
    /// How thick light lines are, in output pixels.
    stroke: i32,
    scale: f32,
}

impl TextGridRenderObject {
    /// Create a text-grid render object.
    ///
    /// # Arguments
    ///
    /// * `grid` - Initial grid contents.
    /// * `cell_width` - Cell width in pixels.
    /// * `cell_height` - Cell height in pixels.
    /// * `font_size` - Font size in pixels.
    /// * `font_stack` - Optional view-local font stack.
    /// * `background_color` - Background color for the whole view.
    /// * `cursor` - Optional cursor.
    /// * `cursor_color` - Cursor overlay color.
    ///
    /// # Returns
    ///
    /// A new [`TextGridRenderObject`].
    pub fn new(
        grid: TextGridBuffer,
        cell_width: f32,
        cell_height: f32,
        font_size: f32,
        font_stack: Option<FontStack>,
        background_color: Color,
        cursor: Option<TextGridCursor>,
        cursor_color: Color,
    ) -> Self {
        Self {
            grid,
            cell_width: cell_width.max(1.0),
            cell_height: cell_height.max(1.0),
            font_size: font_size.max(1.0),
            font_stack: font_stack.map(Arc::new),
            default_fonts: [None, None],
            font_revision: None,
            background_color,
            cursor,
            cursor_color,
            size: Size::ZERO,
            buffer: None,
        }
    }

    /// Find the default fonts for the characters of the grid.
    fn update_default_fonts(&mut self) {
        if self.font_stack.is_some() {
            return;
        }
        // Only these can need another fallback font.
        let mut rare = String::new();
        let mut has_bold = false;
        for cell in self.grid.cells() {
            has_bold |= cell.bold;
            if !cell.ch.is_ascii() && !text_grid_boxdraw::is_drawn(cell.ch) {
                rare.push(cell.ch);
            }
        }
        if rare.is_empty()
            && self.font_revision == Some(graphics::text_font_revision())
            && (!has_bold || self.default_fonts[1].is_some())
        {
            return;
        }
        let plain = FontVariant::new().monospaced();
        let bold = plain.weight(FontWeight::Bold);
        self.default_fonts = [
            graphics::font_variant_stack(&rare, plain),
            has_bold
                .then(|| graphics::font_variant_stack(&rare, bold))
                .flatten(),
        ];
        self.font_revision = Some(graphics::text_font_revision());
    }

    fn cell_metrics(&self) -> CellMetrics {
        let font = self.font_stack.as_ref().or(self.default_fonts[0].as_ref());
        let line_height = match font {
            Some(font) => graphics::line_height_sized_with_font_stack(self.font_size, font),
            None => graphics::line_height_sized(self.font_size),
        };
        let text_top = libm::floorf((self.cell_height - line_height as f32) / 2.0).max(0.0);
        let scale = graphics::current_scale_milli() as f32 / 1000.0;
        let side = self.cell_width.min(self.cell_height);
        CellMetrics {
            text_top,
            stroke: libm::roundf(side * scale / 8.0).max(1.0) as i32,
            scale,
        }
    }

    fn grid_pixel_width(&self) -> u32 {
        libm::ceilf(self.grid.columns() as f32 * self.cell_width).max(0.0) as u32
    }

    fn grid_pixel_height(&self) -> u32 {
        libm::ceilf(self.grid.rows() as f32 * self.cell_height).max(0.0) as u32
    }

    fn visible_columns(&self, width: u32) -> usize {
        let columns = libm::ceilf(width as f32 / self.cell_width).max(0.0) as usize;
        columns.min(self.grid.columns())
    }

    fn visible_rows(&self, height: u32) -> usize {
        let rows = libm::ceilf(height as f32 / self.cell_height).max(0.0) as usize;
        rows.min(self.grid.rows())
    }

    fn paint_cell(
        &self,
        ctx: &mut PaintContext,
        origin: Point,
        index: usize,
        metrics: CellMetrics,
        background_only: bool,
    ) {
        let columns = self.grid.columns();
        if columns == 0 {
            return;
        }

        let column = index % columns;
        let row = index / columns;
        let x = libm::floorf(column as f32 * self.cell_width) as i32;
        let y = libm::floorf(row as f32 * self.cell_height) as i32;
        if x as f32 >= self.size.width || y as f32 >= self.size.height {
            return;
        }

        let Some(cell) = self.grid.cells().get(index).copied() else {
            return;
        };
        if cell.ch == '\0' {
            return;
        }

        let cell_span =
            text_grid_cell_width(cell.ch).min(self.grid.columns().saturating_sub(column).max(1));
        let w = libm::ceilf(self.cell_width * cell_span as f32) as u32;
        let h = libm::ceilf(self.cell_height) as u32;
        let (mut foreground, background) = if cell.inverse {
            (cell.background, cell.foreground)
        } else {
            (cell.foreground, cell.background)
        };
        if cell.faint {
            foreground = dim_color(foreground);
        }

        if background_only {
            ctx.fill_rect(
                Rect::new(
                    Point::new(origin.x + x as f32, origin.y + y as f32),
                    Size::new(w as f32, h as f32),
                ),
                background,
            );
            return;
        }

        if cell.ch != ' ' && cell.ch != '\0' {
            if text_grid_boxdraw::is_drawn(cell.ch) {
                // Each edge is rounded once, so that the next cell begins at it.
                let edge = |origin: f32, index: usize, size: f32| {
                    let logical = origin + libm::floorf(index as f32 * size);
                    graphics::half_up(logical * metrics.scale) as i32
                };
                let pixels = CellPixels {
                    left: edge(origin.x, column, self.cell_width),
                    top: edge(origin.y, row, self.cell_height),
                    right: edge(origin.x, column + cell_span, self.cell_width),
                    bottom: edge(origin.y, row + 1, self.cell_height),
                    stroke: metrics.stroke,
                    scale: metrics.scale,
                };
                text_grid_boxdraw::paint_box_drawing_char(ctx, pixels, cell.ch, foreground);
            } else {
                let mut encoded = [0u8; 4];
                let text = String::from(&*cell.ch.encode_utf8(&mut encoded));
                let at = Point::new(origin.x + x as f32, origin.y + y as f32 + metrics.text_top);
                let real_bold = self.default_fonts[1].as_ref().filter(|_| cell.bold);
                let font = self
                    .font_stack
                    .as_ref()
                    .or(real_bold)
                    .or(self.default_fonts[0].as_ref());
                if cell.bold && (self.font_stack.is_some() || real_bold.is_none()) {
                    let shifted = Point::new(at.x + 1.0, at.y);
                    self.paint_text(ctx, shifted, text.clone(), foreground, font);
                }
                self.paint_text(ctx, at, text, foreground, font);
            }
        }

        let line_thickness = (libm::ceilf(self.font_size / 12.0) as u32).max(1);
        if cell.underline {
            let underline_thickness = line_thickness.max(cell.underline_thickness as u32);
            let line_y = y + h.saturating_sub(underline_thickness).saturating_sub(1) as i32;
            ctx.fill_rect(
                Rect::new(
                    Point::new(origin.x + x as f32, origin.y + line_y.max(y) as f32),
                    Size::new(w as f32, underline_thickness as f32),
                ),
                cell.underline_color.unwrap_or(foreground),
            );
        }
        if cell.strikethrough {
            let line_y = y + (h / 2) as i32;
            ctx.fill_rect(
                Rect::new(
                    Point::new(origin.x + x as f32, origin.y + line_y as f32),
                    Size::new(w as f32, line_thickness as f32),
                ),
                foreground,
            );
        }
    }

    fn paint_remainder(&self, ctx: &mut PaintContext, origin: Point, width: u32, height: u32) {
        let background = self.background_color;
        let grid_width = self.grid_pixel_width().min(width);
        let grid_height = self.grid_pixel_height().min(height);
        if grid_width < width {
            ctx.fill_rect(
                Rect::new(
                    Point::new(origin.x + grid_width as f32, origin.y),
                    Size::new((width - grid_width) as f32, height as f32),
                ),
                background,
            );
        }
        if grid_height < height {
            ctx.fill_rect(
                Rect::new(
                    Point::new(origin.x, origin.y + grid_height as f32),
                    Size::new(grid_width as f32, (height - grid_height) as f32),
                ),
                background,
            );
        }
    }

    fn paint_text(
        &self,
        ctx: &mut PaintContext,
        origin: Point,
        text: String,
        color: Color,
        font: Option<&Arc<FontStack>>,
    ) {
        if let Some(font) = font {
            ctx.draw_text_with_font_stack(origin, text, color, self.font_size, Arc::clone(font));
        } else {
            ctx.draw_text(origin, text, color, self.font_size);
        }
    }

    fn paint_cursor(&self, ctx: &mut PaintContext, origin: Point) {
        let Some(cursor) = self.cursor else {
            return;
        };
        if !cursor.visible || self.grid.index(cursor.column, cursor.row).is_none() {
            return;
        }
        let x = libm::floorf(cursor.column as f32 * self.cell_width);
        let y = libm::floorf(cursor.row as f32 * self.cell_height);
        if x >= self.size.width || y >= self.size.height {
            return;
        }
        let w = libm::ceilf(self.cell_width).max(1.0);
        let h = libm::ceilf(self.cell_height).max(1.0) as u32;
        let cursor_height = (h / 5).max(2);
        ctx.fill_rect(
            Rect::new(
                Point::new(
                    origin.x + x,
                    origin.y + y + h.saturating_sub(cursor_height) as f32,
                ),
                Size::new(w, cursor_height as f32),
            ),
            self.cursor_color,
        );
    }
}

impl RenderObject for TextGridRenderObject {
    fn accessibility(&self) -> Option<crate::accessibility::AccessibilityInfo> {
        use crate::accessibility::{AccessibilityProperties, AccessibilityRole, AccessibilityText};
        let mut text = alloc::string::String::new();
        let mut caret = 0;
        // The second cell of a wide character is null.
        fn characters(cells: &[TextGridCell]) -> impl Iterator<Item = char> {
            cells.iter().map(|cell| cell.ch).filter(|ch| *ch != '\0')
        }
        for (index, row) in self
            .grid
            .cells()
            .chunks(self.grid.columns().max(1))
            .enumerate()
        {
            if let Some(cursor) = self.cursor.filter(|cursor| cursor.row == index) {
                let before = characters(&row[..cursor.column.min(row.len())]);
                caret = text.len() + before.map(char::len_utf8).sum::<usize>();
            }
            text.extend(characters(row));
            text.truncate(text.trim_end_matches(' ').len());
            text.push('\n');
        }
        text.truncate(text.trim_end().len());
        let mut properties = AccessibilityProperties::new(AccessibilityRole::Terminal);
        properties.text = Some(AccessibilityText {
            document: crate::views::TextDocument::from_str(&text),
            selection: crate::views::TextSelection::collapsed(text.floor_char_boundary(caret)),
        });
        Some(properties.into())
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        let natural_width = self.grid.columns() as f32 * self.cell_width;
        let natural_height = self.grid.rows() as f32 * self.cell_height;

        let width = if constraints.is_tight_width()
            && constraints.max_width.is_finite()
            && constraints.max_width > 0.0
        {
            constraints.max_width.max(1.0)
        } else if constraints.max_width.is_finite() && constraints.max_width > 0.0 {
            natural_width
                .min(constraints.max_width)
                .max(constraints.min_width)
        } else {
            natural_width.max(constraints.min_width).max(1.0)
        };
        let height = if constraints.is_tight_height()
            && constraints.max_height.is_finite()
            && constraints.max_height > 0.0
        {
            constraints.max_height.max(1.0)
        } else if constraints.max_height.is_finite() && constraints.max_height > 0.0 {
            natural_height
                .min(constraints.max_height)
                .max(constraints.min_height)
        } else {
            natural_height.max(constraints.min_height).max(1.0)
        };

        self.size = Size { width, height };
        let w = libm::ceilf(width).max(1.0) as u32;
        let h = libm::ceilf(height).max(1.0) as u32;
        let needs_resize = self.buffer.as_ref().map_or(true, |buffer| {
            buffer.logical_width() != w || buffer.logical_height() != h
        });
        if needs_resize {
            self.buffer = Some(Buffer::from_logical_dimensions(w, h));
        }
        self.update_default_fonts();

        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, point: Point) -> bool {
        point.x >= 0.0 && point.y >= 0.0 && point.x < self.size.width && point.y < self.size.height
    }

    fn render(&mut self) {
        let Some(mut buffer) = self.buffer.take() else {
            return;
        };

        let mut ctx = PaintContext::new();
        self.paint(&mut ctx, Point::ZERO);
        #[allow(deprecated)]
        crate::renderer::CpuPaintRenderer::execute_into_buffer(
            &mut buffer,
            Color::CLEAR,
            &ctx,
            None,
        );
        self.buffer = Some(buffer);
    }

    fn get_buffer(&self) -> Option<&Buffer> {
        self.buffer.as_ref()
    }

    fn clear_buffer(&mut self) {
        self.buffer = None;
    }

    fn paint(&self, ctx: &mut PaintContext, origin: Point) -> bool {
        let width = libm::ceilf(self.size.width).max(1.0) as u32;
        let height = libm::ceilf(self.size.height).max(1.0) as u32;
        ctx.fill_rect(Rect::new(origin, self.size), self.background_color);
        let visible_columns = self.visible_columns(width);
        let visible_rows = self.visible_rows(height);
        let columns = self.grid.columns();
        let metrics = self.cell_metrics();
        // At fractional output scales, adjacent background rectangles can
        // cover the same physical pixel. Paint them before any glyph ink so
        // the next cell cannot erase a descender or an antialiased edge.
        for background_only in [true, false] {
            for row in 0..visible_rows {
                let row_start = row.saturating_mul(columns);
                for column in 0..visible_columns {
                    self.paint_cell(ctx, origin, row_start + column, metrics, background_only);
                }
            }
        }
        self.paint_remainder(ctx, origin, width, height);
        self.paint_cursor(ctx, origin);
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn update(&mut self, new_view: &dyn View) -> UpdateResult {
        let Some(text_grid) = new_view.as_any().downcast_ref::<TextGrid>() else {
            return UpdateResult::Replaced;
        };

        let mut changed = false;
        let new_grid = text_grid.buffer.get();
        if self.cell_width != text_grid.cell_width
            || self.cell_height != text_grid.cell_height
            || self.font_size != text_grid.font_size
        {
            self.cell_width = text_grid.cell_width;
            self.cell_height = text_grid.cell_height;
            self.font_size = text_grid.font_size;
            changed = true;
        }
        if font_stack_id(self.font_stack.as_deref())
            != font_stack_id(text_grid.font_stack.as_deref())
        {
            self.font_stack = text_grid.font_stack.clone();
            changed = true;
        }
        if self.background_color != text_grid.background_color {
            self.background_color = text_grid.background_color;
            changed = true;
        }
        if self.cursor_color != text_grid.cursor_color {
            self.cursor_color = text_grid.cursor_color;
            changed = true;
        }
        if self.cursor != text_grid.cursor {
            self.cursor = text_grid.cursor;
            changed = true;
        }

        if self.grid != new_grid {
            self.grid = new_grid;
            changed = true;
        }

        if changed {
            self.update_default_fonts();
            UpdateResult::Updated
        } else {
            UpdateResult::NoChange
        }
    }
}
