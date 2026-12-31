//! Drawing shapes, lines, text and images.
//!
//! What gives an application something to draw on hands it a [`PaintContext`].
//! This module and the methods of the context that draw belong to the
//! application API and stay compatible. What was recorded, and how a renderer
//! reads it, is in [`backend`](crate::backend).
//!
//! ```
//! use scarlet_ui_core::drawing::{PaintContext, path_triangle};
//! use scarlet_ui_core::{Color, Point, Rect};
//!
//! /// A bar with a mark above its middle.
//! fn draw(ctx: &mut PaintContext<'_>) {
//!     let bar = Rect::from_xywh(0.0, 8.0, 60.0, 4.0);
//!     ctx.fill_rounded_rect(bar, 2.0, Color::BLUE);
//!     let mark = path_triangle(
//!         Point::new(26.0, 0.0),
//!         Point::new(34.0, 0.0),
//!         Point::new(30.0, 6.0),
//!     );
//!     ctx.fill_path(mark, Color::RED);
//! }
//! # let mut ctx = PaintContext::new();
//! # draw(&mut ctx);
//! # assert!(!ctx.is_empty());
//! ```

#[doc(inline)]
pub use crate::renderer::{
    PaintContext, Path, path_circle, path_rect, path_rounded_rect, path_triangle,
};
#[doc(inline)]
pub use crate::shape::Outline;
