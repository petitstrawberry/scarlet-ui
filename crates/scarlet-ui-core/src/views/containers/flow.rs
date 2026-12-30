//! FlowStack - children in lines that wrap

use super::ViewTuple;
use crate::element::{
    ChildViews, Element, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::geometry::{Alignment, Point, Size};
use crate::view::View;
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;

/// Places its children next to each other and goes on in the next line where
/// one does not fit any more, for example for tags or a tool bar.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let tags = ["Rust", "User interfaces", "Open source"];
/// let view = FlowStack::new(tags.map(Text::new).to_vec()).spacing(8.0);
/// ```
pub struct FlowStack<C: ViewTuple> {
    /// Shared, because the element keeps the view that describes it.
    content: Arc<C>,
    options: Options,
}

#[derive(Clone, Copy, PartialEq)]
struct Options {
    spacing: f32,
    line_spacing: f32,
    alignment: Alignment,
}

impl<C: ViewTuple> FlowStack<C> {
    pub fn new(content: C) -> Self {
        Self {
            content: Arc::new(content),
            options: Options {
                spacing: 8.0,
                line_spacing: 8.0,
                alignment: Alignment::Leading,
            },
        }
    }

    /// Space between children and between lines, 8 logical pixels unless set.
    pub fn spacing(mut self, spacing: f32) -> Self {
        self.options.spacing = spacing;
        self.options.line_spacing = spacing;
        self
    }

    /// Space between lines, if it differs from that between children.
    pub fn line_spacing(mut self, spacing: f32) -> Self {
        self.options.line_spacing = spacing;
        self
    }

    /// Where lines that are shorter than others are, and where a child is in
    /// its line if others are higher. [`Alignment::Leading`] unless set.
    pub fn alignment(mut self, alignment: Alignment) -> Self {
        self.options.alignment = alignment;
        self
    }
}

impl<C: ViewTuple> Clone for FlowStack<C> {
    fn clone(&self) -> Self {
        Self {
            content: Arc::clone(&self.content),
            options: self.options,
        }
    }
}

impl<C: ViewTuple + 'static> View for FlowStack<C> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_child_views(
            self.clone(),
            |view| FlowRenderObject {
                options: view.options,
                size: Size::ZERO,
            },
            Some(|object: &mut FlowRenderObject, view: &Self| {
                if core::mem::replace(&mut object.options, view.options) == view.options {
                    UpdateResult::NoChange
                } else {
                    UpdateResult::Updated
                }
            }),
            ChildViews::List(|view| view.content.view_refs()),
        ))
    }

    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        let mut listenables = Vec::new();
        self.content.collect_listenables(&mut listenables);
        listenables
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct FlowRenderObject {
    options: Options,
    size: Size,
}

struct Line {
    end: usize,
    width: f32,
    height: f32,
}

impl ElementRenderObject for FlowRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn keeps_leaving_children(&self) -> bool {
        true
    }

    fn animates_child_positions(&self) -> bool {
        true
    }

    fn update_needs_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = constraints.constrain(Size::ZERO);
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        let Options {
            spacing,
            line_spacing,
            alignment,
        } = self.options;
        let offered = LayoutConstraints::loose(constraints.max_width, f32::INFINITY);
        let mut sizes: Vec<Size> = Vec::with_capacity(children.len());
        let mut lines: Vec<Line> = Vec::new();
        for (index, child) in children.iter_mut().enumerate() {
            let size = child.layout(offered);
            sizes.push(size);
            match lines.last_mut() {
                // Sums of fractions can be a little more than what was measured.
                Some(line) if line.width + spacing + size.width <= constraints.max_width + 0.01 => {
                    line.end = index + 1;
                    line.width += spacing + size.width;
                    line.height = line.height.max(size.height);
                }
                _ => lines.push(Line {
                    end: index + 1,
                    width: size.width,
                    height: size.height,
                }),
            }
        }
        let gaps = lines.len().saturating_sub(1) as f32 * line_spacing;
        let content = Size::new(
            lines.iter().map(|line| line.width).fold(0.0, f32::max),
            lines.iter().map(|line| line.height).sum::<f32>() + gaps,
        );
        self.size = constraints.constrain(content);
        let (across, down) = parts(alignment);
        let mut top = (self.size.height - content.height).max(0.0) * down;
        let mut index = 0;
        for line in &lines {
            let mut x = (self.size.width - line.width).max(0.0) * across;
            for (child, size) in children[index..line.end].iter_mut().zip(&sizes[index..]) {
                let y = top + (line.height - size.height) * down;
                child.set_position(Point::new(x, y));
                x += size.width + spacing;
            }
            top += line.height + line_spacing;
            index = line.end;
        }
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

/// How much of the free space is before the content, across and down.
fn parts(alignment: Alignment) -> (f32, f32) {
    let across = match alignment {
        Alignment::TopLeading | Alignment::Leading | Alignment::BottomLeading => 0.0,
        Alignment::TopTrailing | Alignment::Trailing | Alignment::BottomTrailing => 1.0,
        _ => 0.5,
    };
    let down = match alignment {
        Alignment::TopLeading | Alignment::Top | Alignment::TopTrailing => 0.0,
        Alignment::BottomLeading | Alignment::Bottom | Alignment::BottomTrailing => 1.0,
        _ => 0.5,
    };
    (across, down)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::ViewExt;
    use crate::views::Rectangle;

    fn place(sizes: &[(f32, f32)], width: f32, alignment: Alignment) -> (Size, Vec<Point>) {
        let boxes: Vec<_> = (sizes.iter())
            .map(|size| Rectangle::new().frame(size.0, size.1))
            .collect();
        let flow = FlowStack::new(boxes).spacing(10.0).line_spacing(4.0);
        let mut element = flow.alignment(alignment).create_element();
        let size = element.layout(LayoutConstraints::loose(width, 500.0));
        (
            size,
            element
                .children()
                .iter()
                .map(|child| child.position())
                .collect(),
        )
    }

    #[test]
    fn a_child_that_does_not_fit_starts_the_next_line() {
        let boxes = [(40.0, 20.0), (50.0, 30.0), (30.0, 10.0)];
        let (size, at) = place(&boxes, 100.0, Alignment::TopLeading);
        assert_eq!(size, Size::new(100.0, 44.0));
        assert_eq!(
            at,
            [
                Point::new(0.0, 0.0),
                Point::new(50.0, 0.0),
                Point::new(0.0, 34.0)
            ]
        );
        let (size, _) = place(&boxes, 99.0, Alignment::TopLeading);
        assert_eq!(size, Size::new(90.0, 54.0));
        let (size, _) = place(&boxes, f32::INFINITY, Alignment::TopLeading);
        assert_eq!(size, Size::new(140.0, 30.0));
        assert_eq!(place(&[], 100.0, Alignment::Center).0, Size::ZERO);
    }

    #[test]
    fn lines_and_children_are_aligned() {
        let boxes = [(40.0, 20.0), (50.0, 30.0), (30.0, 10.0)];
        let (_, at) = place(&boxes, 100.0, Alignment::Center);
        assert_eq!(
            at,
            [
                Point::new(0.0, 5.0),
                Point::new(50.0, 0.0),
                Point::new(35.0, 34.0)
            ]
        );
        let (_, at) = place(&boxes, 100.0, Alignment::BottomTrailing);
        assert_eq!(
            at,
            [
                Point::new(0.0, 10.0),
                Point::new(50.0, 0.0),
                Point::new(70.0, 34.0)
            ]
        );
    }

    #[test]
    fn a_child_that_is_too_wide_is_narrowed() {
        let wide = crate::views::Text::new("Some words that wrap").line_limit(None);
        let mut element =
            FlowStack::new((wide, Rectangle::new().frame(10.0, 10.0))).create_element();
        let size = element.layout(LayoutConstraints::loose(60.0, 500.0));
        assert!(size.width <= 60.0 && element.children()[1].position().y > 20.0);
    }
}
