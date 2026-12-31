//! Where the parts of a document go, and the marks next to them.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;

use crate::accessibility::{AccessibilityInfo, AccessibilityProperties, AccessibilityRole};
use crate::color::{AdaptiveColor, Color, ColorPalette};
use crate::element::{
    ChildViews, Element, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::geometry::{Point, Rect, Size};
use crate::graphics::TextMeasure;
use crate::renderer::PaintContext;
use crate::view::View;
use crate::views::TextAlignment;
use crate::views::containers::ViewRef;

/// What is next to or behind some blocks.
#[derive(Clone, PartialEq)]
pub(super) enum Mark {
    None,
    /// A line along a quote.
    Bar(AdaptiveColor),
    Bullet(usize),
    /// A number, and the width of the widest one in the list.
    Number(String, f32),
    Check(bool),
    /// The background of code.
    Panel,
}

pub(super) fn number_width(number: u32, font_size: f32) -> f32 {
    let text = alloc::format!("{number}.");
    TextMeasure::new(&text, font_size).size(&text).0 as f32
}

/// Views below each other with a mark.
#[derive(Clone)]
pub(super) struct Arranged {
    children: Arc<Vec<Box<dyn View>>>,
    look: Look,
}

#[derive(Clone, PartialEq)]
struct Look {
    mark: Mark,
    font_size: f32,
    /// The room above each view.
    gaps: Vec<f32>,
}

impl Arranged {
    pub fn new(font_size: f32) -> Self {
        Self {
            children: Arc::new(Vec::new()),
            look: Look {
                mark: Mark::None,
                font_size,
                gaps: Vec::new(),
            },
        }
    }

    pub fn push(&mut self, gap: f32, view: impl View) {
        self.look.gaps.push(gap);
        if let Some(children) = Arc::get_mut(&mut self.children) {
            children.push(Box::new(view));
        }
    }

    /// Have room above the first view.
    pub fn space_above(&mut self, gap: f32) {
        if let Some(first) = self.look.gaps.first_mut() {
            *first = gap;
        }
    }

    pub fn marked(mut self, mark: Mark) -> Self {
        self.look.mark = mark;
        self
    }
}

fn refs(views: &[Box<dyn View>]) -> Vec<ViewRef<'_>> {
    (views.iter())
        .map(|view| ViewRef::Borrowed(view.as_ref()))
        .collect()
}

impl View for Arranged {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_child_views(
            self.clone(),
            |view| ArrangedRenderObject {
                look: view.look.clone(),
                size: Size::ZERO,
            },
            Some(|object: &mut ArrangedRenderObject, view: &Self| {
                if object.look == view.look {
                    return UpdateResult::NoChange;
                }
                object.look = view.look.clone();
                UpdateResult::Updated
            }),
            ChildViews::List(|view| refs(&view.children)),
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct ArrangedRenderObject {
    look: Look,
    size: Size,
}

impl ArrangedRenderObject {
    /// The room before the content, and above and below it.
    fn insets(&self) -> (f32, f32) {
        let size = self.look.font_size;
        match &self.look.mark {
            Mark::None => (0.0, 0.0),
            Mark::Panel => (libm::roundf(size * 0.85), libm::roundf(size * 0.75)),
            Mark::Number(_, width) => (libm::ceilf((width + size * 0.6).max(size * 1.7)), 0.0),
            _ => (libm::roundf(size * 1.7), 0.0),
        }
    }
}

impl ElementRenderObject for ArrangedRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn update_needs_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.layout_with_children(constraints, &mut [])
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        let (left, above) = self.insets();
        let is_panel = self.look.mark == Mark::Panel;
        let right = if is_panel { left } else { 0.0 };
        let room = (constraints.max_width - left - right).max(0.0);
        let mut width: f32 = 0.0;
        let mut top = above;
        for (index, child) in children.iter_mut().enumerate() {
            top += self.look.gaps.get(index).copied().unwrap_or(0.0);
            let size = child.layout(LayoutConstraints::loose(room, f32::INFINITY));
            child.set_position(Point::new(left, top));
            width = width.max(size.width);
            top += size.height;
        }
        let mut size = Size::new(left + width + right, top + above);
        if is_panel && constraints.max_width.is_finite() {
            size.width = constraints.max_width;
        }
        if !matches!(self.look.mark, Mark::None | Mark::Panel) {
            // Not less than the mark itself, next to an item without text.
            let line = crate::graphics::font_metrics_sized(self.look.font_size).height();
            size.height = size.height.max(libm::ceilf(line));
        }
        self.size = constraints.constrain(size);
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {}

    fn paint(&self, ctx: &mut PaintContext, origin: Point) -> bool {
        let palette = ColorPalette::current();
        let font_size = self.look.font_size;
        let line = crate::graphics::font_metrics_sized(font_size).height();
        let (left, _) = self.insets();
        let square = |side: f32| {
            Rect::from_xywh(
                origin.x + left - side - font_size * 0.5,
                libm::roundf(origin.y + (line - side) * 0.5),
                side,
                side,
            )
        };
        match &self.look.mark {
            Mark::None => {}
            Mark::Bar(color) => {
                let bar = Rect::from_xywh(origin.x, origin.y, 3.0, self.size.height);
                ctx.fill_rounded_rect(bar, 1.5, color.current());
            }
            Mark::Bullet(depth) => {
                let side = libm::roundf(font_size * 0.36).max(3.0);
                let dot = square(side);
                let color = palette.text_primary().with_opacity(0.75);
                match depth % 3 {
                    0 => ctx.fill_rounded_rect(dot, side * 0.5, color),
                    1 => ctx.stroke_rounded_rect(dot, side * 0.5, 1.0, color),
                    _ => ctx.fill_rect(dot, color),
                }
            }
            Mark::Number(number, _) => {
                let width = TextMeasure::new(number, font_size).size(number).0 as f32;
                let x = origin.x + left - width - font_size * 0.45;
                let color = palette.text_primary();
                ctx.draw_text(Point::new(x, origin.y), number.clone(), color, font_size);
            }
            Mark::Check(is_on) => {
                let side = libm::roundf(font_size);
                let mark = square(side);
                if *is_on {
                    ctx.fill_rounded_rect(mark, side * 0.25, palette.primary());
                    let at =
                        |x: f32, y: f32| Point::new(mark.left() + x * side, mark.top() + y * side);
                    let points = alloc::vec![at(0.26, 0.52), at(0.43, 0.69), at(0.74, 0.33)];
                    ctx.stroke_line(points, (side * 0.11).max(1.0), Color::WHITE);
                } else {
                    let edge = palette.text_primary().with_opacity(0.4);
                    ctx.stroke_rounded_rect(mark, side * 0.25, 1.0, edge);
                }
            }
            Mark::Panel => {
                let bounds = Rect::from_xywh(origin.x, origin.y, self.size.width, self.size.height);
                ctx.fill_rounded_rect(bounds, 8.0, palette.text_primary().with_opacity(0.05));
            }
        }
        true
    }

    fn accessibility(&self) -> Option<AccessibilityInfo> {
        let role = match &self.look.mark {
            Mark::Bullet(_) | Mark::Number(..) => AccessibilityRole::ListItem,
            Mark::Check(_) => AccessibilityRole::CheckBox,
            _ => return None,
        };
        let mut properties = AccessibilityProperties::new(role);
        match &self.look.mark {
            Mark::Number(number, _) => properties = properties.label(number.as_str()),
            Mark::Check(is_on) => {
                properties.toggled = Some(*is_on);
                properties.disabled = true;
            }
            _ => {}
        }
        Some(properties.into())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The cells of a table, row after row, with a title.
#[derive(Clone)]
pub(super) struct Cells {
    cells: Arc<Vec<Box<dyn View>>>,
    columns: Vec<TextAlignment>,
    font_size: f32,
}

impl Cells {
    pub fn new(cells: Vec<Box<dyn View>>, columns: Vec<TextAlignment>, font_size: f32) -> Self {
        Self {
            cells: Arc::new(cells),
            columns,
            font_size,
        }
    }
}

impl View for Cells {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_child_views(
            self.clone(),
            |view| CellsRenderObject {
                columns: view.columns.clone(),
                font_size: view.font_size,
                rows: Vec::new(),
                size: Size::ZERO,
            },
            Some(|object: &mut CellsRenderObject, view: &Self| {
                if object.columns == view.columns && object.font_size == view.font_size {
                    return UpdateResult::NoChange;
                }
                object.columns.clone_from(&view.columns);
                object.font_size = view.font_size;
                UpdateResult::Updated
            }),
            ChildViews::List(|view| refs(&view.cells)),
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct CellsRenderObject {
    columns: Vec<TextAlignment>,
    font_size: f32,
    /// Where each row ends.
    rows: Vec<f32>,
    size: Size,
}

/// Make columns narrower until they fit, beginning with the widest.
fn narrow(widths: &mut [f32], room: f32) {
    if widths.iter().sum::<f32>() <= room {
        return;
    }
    let mut sorted = widths.to_vec();
    sorted.sort_by(f32::total_cmp);
    let mut left = room.max(0.0);
    let mut limit = 0.0;
    for (index, width) in sorted.iter().enumerate() {
        limit = left / (sorted.len() - index) as f32;
        if *width > limit {
            break;
        }
        left -= width;
    }
    for width in widths {
        *width = width.min(libm::floorf(limit));
    }
}

impl ElementRenderObject for CellsRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn update_needs_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.layout_with_children(constraints, &mut [])
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        let count = self.columns.len().max(1);
        let across = libm::roundf(self.font_size * 0.8);
        let down = libm::roundf(self.font_size * 0.4);
        let mut widths = alloc::vec![0.0f32; count];
        let free = LayoutConstraints::loose(f32::INFINITY, f32::INFINITY);
        for (index, cell) in children.iter_mut().enumerate() {
            let width = &mut widths[index % count];
            *width = width.max(libm::ceilf(cell.layout(free).width));
        }
        narrow(
            &mut widths,
            constraints.max_width - across * 2.0 * count as f32,
        );
        self.rows.clear();
        let mut top = 0.0;
        for row in children.chunks_mut(count) {
            let mut height: f32 = 0.0;
            let mut left = 0.0;
            for ((cell, width), column) in row.iter_mut().zip(&widths).zip(&self.columns) {
                let size = cell.layout(LayoutConstraints::loose(*width, f32::INFINITY));
                let part = match column {
                    TextAlignment::Leading => 0.0,
                    TextAlignment::Center => 0.5,
                    TextAlignment::Trailing => 1.0,
                };
                let x = left + across + (width - size.width).max(0.0) * part;
                cell.set_position(Point::new(x, top + down));
                left += width + across * 2.0;
                height = height.max(size.height);
            }
            top += height + down * 2.0;
            self.rows.push(top);
        }
        let width = widths.iter().map(|width| width + across * 2.0).sum();
        self.size = constraints.constrain(Size::new(width, top));
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {}

    fn paint(&self, ctx: &mut PaintContext, origin: Point) -> bool {
        let palette = ColorPalette::current();
        let line = palette.text_primary().with_opacity(0.14);
        let bounds = Rect::from_xywh(origin.x, origin.y, self.size.width, self.size.height);
        if let Some(end) = self.rows.first() {
            // Only its upper corners are round, unless it is the only row.
            let title = Rect::from_xywh(origin.x, origin.y, self.size.width, *end);
            let below = (self.size.height - end).clamp(0.0, 6.0);
            let round = Rect::from_xywh(origin.x, origin.y, self.size.width, end + below);
            ctx.push_clip(title);
            ctx.fill_rounded_rect(round, 6.0, palette.text_primary().with_opacity(0.05));
            ctx.pop_clip();
        }
        for end in self.rows.iter().rev().skip(1) {
            let y = libm::roundf(origin.y + end);
            // The outline is translucent, so a line across it would show.
            let inside = (self.size.width - 2.0).max(0.0);
            ctx.fill_rect(Rect::from_xywh(origin.x + 1.0, y, inside, 1.0), line);
        }
        ctx.stroke_rounded_rect(bounds, 6.0, 1.0, line);
        true
    }

    fn accessibility(&self) -> Option<AccessibilityInfo> {
        Some(AccessibilityProperties::new(AccessibilityRole::Table).into())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
