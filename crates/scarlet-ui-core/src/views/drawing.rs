//! Drawing View - shapes, lines, text and images that an application draws
//!
//! The commands of a drawing are recorded once and replayed by the pipeline,
//! which asks again only when the element is dirty, resized or recolored.

use crate::element::{
    Element, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::geometry::{Affine, EdgeInsets, Point, Size};
use crate::renderer::PaintContext;
use crate::state::{InvalidationKind, Listenable, SubscriptionId};
use crate::view::View;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::{Any, TypeId};

/// A view that an application draws with shapes, lines, text and images.
///
/// ```rust
/// use scarlet_ui_core::generate_state_id;
/// use scarlet_ui_core::prelude::*;
///
/// let level = State::new(generate_state_id(), 0.4_f32);
/// let gauge = {
///     let shown = level.clone();
///     Drawing::new(move |ctx, size| {
///         let bar = Rect::from_xywh(0.0, 0.0, size.width * shown.get(), size.height);
///         ctx.fill_rounded_rect(bar, 3.0, ColorPalette::current().primary());
///     })
///     .redraw_on(&level)
///     .frame(120.0, 6.0)
/// };
/// # gauge.create_element();
/// ```
///
/// It takes all the space it is offered, and its ideal size where there is no
/// limit. The origin is its upper left corner. It is not clipped. Its commands
/// are kept: scrolling or moving it does not draw again.
///
/// It cannot blur what is behind it; that takes a [`Surface`](crate::Surface)
/// of glass. For pixels that you compute, use [`CanvasView`](crate::CanvasView).
#[derive(Clone)]
pub struct Drawing {
    draw: Rc<dyn Fn(&mut PaintContext<'_>, Size)>,
    shown: Option<Shown>,
    redraw: Vec<RedrawOn>,
    ideal: Size,
    outsets: EdgeInsets,
}

impl Drawing {
    /// Draw with `draw`, which gets the size of the view.
    ///
    /// It runs again when the size or the surrounding colors change, when a
    /// state given to [`redraw_on`](Self::redraw_on) changes, and when the
    /// surrounding view is described again. Reading a state in it is not
    /// enough to follow that state.
    ///
    /// It must have no effect besides drawing: it may run more than once, or
    /// not at all. Clips and an opacity that it leaves behind end with it, and
    /// an opacity is a part of the one around the view.
    pub fn new(draw: impl Fn(&mut PaintContext<'_>, Size) + 'static) -> Self {
        Self {
            draw: Rc::new(draw),
            shown: None,
            redraw: Vec::new(),
            ideal: Size::new(100.0, 100.0),
            outsets: EdgeInsets::ZERO,
        }
    }

    /// Draw `value`, and draw it again only once it is different.
    ///
    /// Everything that `draw` shows has to be in `value` or in a state given to
    /// [`redraw_on`](Self::redraw_on). Something else that it captures can
    /// change without being seen.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// fn dot(selected: bool) -> impl View + Clone {
    ///     Drawing::of(selected, |ctx, size, &selected| {
    ///         let center = Point::new(size.width / 2.0, size.height / 2.0);
    ///         let radius = if selected { 6.0 } else { 3.0 };
    ///         ctx.fill_circle(center, radius, ColorPalette::current().primary());
    ///     })
    ///     .frame(12.0, 12.0)
    /// }
    /// # dot(true).create_element();
    /// ```
    pub fn of<T, F>(value: T, draw: F) -> Self
    where
        T: PartialEq + 'static,
        F: Fn(&mut PaintContext<'_>, Size, &T) + 'static,
    {
        let value = Rc::new(value);
        let shown = Shown {
            value: value.clone(),
            same: same::<T>,
            draw: TypeId::of::<F>(),
        };
        Self {
            shown: Some(shown),
            ..Self::new(move |ctx, size| draw(ctx, size, &value))
        }
    }

    /// Draw again when `state` changes, without describing or laying out
    /// anything. Can be used several times.
    pub fn redraw_on(mut self, state: &(impl Listenable + Clone + 'static)) -> Self {
        let state = Rc::new(state.clone());
        self.redraw.push(RedrawOn {
            state: state.clone(),
            any: state,
        });
        self
    }

    /// The size where the parent sets no limit, 100 by 100 unless set.
    pub fn ideal_size(mut self, width: f32, height: f32) -> Self {
        self.ideal = Size::new(width, height);
        self
    }

    /// How far the drawing goes beyond the bounds of the view, for example with
    /// a shadow.
    ///
    /// What is drawn farther out than this can be cut off or remain on the
    /// screen.
    pub fn paint_outsets(mut self, outsets: EdgeInsets) -> Self {
        self.outsets = outsets;
        self
    }

    /// Whether this is known to draw what `other` does.
    fn draws_like(&self, other: &Self) -> bool {
        let same_value = match (&self.shown, &other.shown) {
            (Some(a), Some(b)) => a.draw == b.draw && (a.same)(a.value.as_ref(), b.value.as_ref()),
            _ => false,
        };
        same_value
            && self.outsets == other.outsets
            && self.redraw.len() == other.redraw.len()
            && (self.redraw.iter())
                .zip(&other.redraw)
                .all(|(a, b)| a.state.is_same_source(b.any.as_ref()))
    }
}

impl View for Drawing {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            DrawingRenderObject::new,
            DrawingRenderObject::show,
            |_| Vec::new(),
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        (self.redraw.iter())
            .map(|state| state as &dyn Listenable)
            .collect()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// What a drawing was described with.
#[derive(Clone)]
struct Shown {
    value: Rc<dyn Any>,
    same: fn(&dyn Any, &dyn Any) -> bool,
    /// Another closure can draw an equal value in another way.
    draw: TypeId,
}

fn same<T: PartialEq + 'static>(a: &dyn Any, b: &dyn Any) -> bool {
    match (a.downcast_ref::<T>(), b.downcast_ref::<T>()) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// A state whose changes only concern the paint of the element.
#[derive(Clone)]
struct RedrawOn {
    state: Rc<dyn Listenable>,
    /// The same state, for comparing it.
    any: Rc<dyn Any>,
}

impl Listenable for RedrawOn {
    fn subscribe_any(&self, callback: Arc<dyn Fn() + Send + Sync>) -> SubscriptionId {
        self.state.subscribe_any(callback)
    }

    fn unsubscribe(&self, id: SubscriptionId) -> bool {
        self.state.unsubscribe(id)
    }

    fn invalidation_kind(&self) -> InvalidationKind {
        InvalidationKind::SelfPaint
    }
}

pub(crate) struct DrawingRenderObject {
    view: Drawing,
    size: Size,
    /// The ideal size is not the one of the last layout.
    resized: bool,
}

impl DrawingRenderObject {
    fn new(view: &Drawing) -> Self {
        Self {
            view: view.clone(),
            size: Size::ZERO,
            resized: false,
        }
    }

    fn show(&mut self, view: &Drawing) -> UpdateResult {
        let resized = self.view.ideal != view.ideal;
        let same = !resized && self.view.draws_like(view);
        self.resized |= resized;
        // Its closure can draw the same and still hold newer things.
        self.view = view.clone();
        if same {
            UpdateResult::NoChange
        } else {
            UpdateResult::Updated
        }
    }
}

impl ElementRenderObject for DrawingRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        let extent = |min: f32, max: f32, ideal: f32| {
            if max.is_finite() {
                max.max(min)
            } else {
                ideal.max(min)
            }
        };
        let ideal = self.view.ideal;
        self.resized = false;
        self.size = Size::new(
            extent(constraints.min_width, constraints.max_width, ideal.width),
            extent(constraints.min_height, constraints.max_height, ideal.height),
        );
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {}

    fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) -> bool {
        // The retained renderer records each element on its own, at the origin.
        if origin == Point::ZERO && ctx.is_empty() {
            (self.view.draw)(ctx, self.size);
            if ctx.end_open_clips() {
                let recording = core::mem::take(ctx);
                draw_with_opacity(ctx, origin, recording);
            }
        } else {
            let mut recording = PaintContext::new();
            (self.view.draw)(&mut recording, self.size);
            if recording.end_open_clips() {
                draw_with_opacity(ctx, origin, recording);
            } else if !recording.is_empty() {
                ctx.draw_display_list(origin, recording.into_display_list());
            }
        }
        true
    }

    fn paint_outsets(&self) -> EdgeInsets {
        self.view.outsets
    }

    fn update_needs_layout(&self) -> bool {
        self.resized
    }

    fn update_needs_subtree_paint(&self) -> bool {
        false
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Paint a recording that sets an opacity. In a plain list that would replace
/// the opacity around it, also for what is painted next. Behind a map it is a
/// part of the surrounding one and ends with the recording.
fn draw_with_opacity(ctx: &mut PaintContext<'_>, origin: Point, recording: PaintContext<'_>) {
    let place = Affine::IDENTITY.placed_at(origin);
    ctx.draw_transformed(place, recording.into_display_list());
}

#[cfg(test)]
#[path = "drawing_tests.rs"]
mod tests;
