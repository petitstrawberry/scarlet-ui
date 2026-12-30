//! What a picker shows while it is closed, and what keeps its popup open.

use super::{Interaction, draw_label, fitting, label_width};
use crate::color::{Color, ColorPalette};
use crate::element::{Element, ElementRenderObject, LayoutConstraints, UpdateResult};
use crate::geometry::{Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::state::State;
use crate::views::style;
use alloc::boxed::Box;
use core::any::Any;

const PADDING: f32 = 10.0;
const ICON: f32 = 13.0;

pub(super) fn measure(text: &str, constraints: LayoutConstraints) -> Size {
    let content = label_width(text) + style::CONTROL_GAP + ICON;
    let width = (content + 2.0 * PADDING).max(constraints.min_width);
    let height = style::touch_target(style::control_height());
    Size::new(width.min(constraints.max_width), height)
}

/// A field with a text, and at its end what `icon` draws.
pub(super) fn paint(
    ctx: &mut PaintContext,
    bounds: Rect,
    state: &Interaction,
    text: &str,
    icon: impl FnOnce(&mut PaintContext, Rect, Color),
) {
    let palette = ColorPalette::current();
    let radius = style::metrics().control_radius;
    let bounds = face(bounds);
    paint_face(ctx, bounds, radius, state, &palette);
    let place = Rect::from_xywh(
        bounds.right() - PADDING - ICON,
        bounds.center().y - ICON / 2.0,
        ICON,
        ICON,
    );
    let x = bounds.left() + PADDING;
    let text = fitting(text, place.left() - style::CONTROL_GAP - x);
    let color = state.text_color(&palette);
    draw_label(ctx, x, bounds.top(), bounds.size.height, &text, color);
    let color = if state.enabled {
        palette.text_secondary()
    } else {
        palette.text_tertiary()
    };
    icon(ctx, place, color);
    if state.focus_ring {
        style::keyboard_focus(ctx, bounds, radius, None);
    }
}

/// What shows of a field that has room for a finger around it.
pub(super) fn face(bounds: Rect) -> Rect {
    let height = style::control_height().min(bounds.size.height);
    let top = bounds.center().y - height / 2.0;
    Rect::from_xywh(bounds.left(), top, bounds.size.width, height)
}

pub(super) fn paint_face(
    ctx: &mut PaintContext,
    bounds: Rect,
    radius: f32,
    state: &Interaction,
    palette: &ColorPalette,
) {
    ctx.fill_rounded_rect(bounds, radius, state.face(palette, bounds));
    let edge = palette.text_primary().with_opacity(0.14);
    ctx.stroke_rounded_rect(bounds, radius, 1.0, edge);
}

/// Around a field with a popover.
pub(super) struct PopupRenderObject<T = ()> {
    is_open: State<bool>,
    /// What else stays when the picker is described anew.
    pub kept: T,
    size: Size,
}

impl<T> PopupRenderObject<T> {
    pub fn new(is_open: &State<bool>, kept: T) -> Self {
        Self {
            is_open: is_open.clone(),
            kept,
            size: Size::ZERO,
        }
    }

    /// Stay open when the picker is described anew.
    pub fn follow(&mut self, is_open: &State<bool>) -> UpdateResult {
        if self.is_open.get() {
            is_open.set(true);
        }
        self.is_open = is_open.clone();
        UpdateResult::NoChange
    }
}

impl<T: 'static> ElementRenderObject for PopupRenderObject<T> {
    fn layout(&mut self, _: LayoutConstraints) -> Size {
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        self.size = (children.first_mut()).map_or(Size::ZERO, |child| child.layout(constraints));
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
