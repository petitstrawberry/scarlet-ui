//! Background View Modifier
//!
//! Adds a background color behind a child view.

use crate::animation::{Animated, Animation, current_transaction};
use crate::color::{AdaptiveColor, Color};
use crate::element::LayoutConstraints;
use crate::element::{Element, RenderObject, RenderElement, UpdateResult};
use crate::event::{Event, MouseEvent, Phase};
use crate::geometry::{Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::view::View;
use alloc::boxed::Box;
use core::any::Any;
use core::time::Duration;

/// Background view modifier - adds a background color
#[derive(Clone)]
pub struct Background<V: View> {
    inner: V,
    color: AdaptiveColor,
    hover_color: Option<AdaptiveColor>,
}

impl<V: View> Background<V> {
    /// Create a new Background modifier
    pub fn new(inner: V, color: impl Into<AdaptiveColor>) -> Self {
        Self {
            inner,
            color: color.into(),
            hover_color: None,
        }
    }

    /// Paint this color while the pointer is over the view.
    ///
    /// Hover stays in the render object, so changing it repaints this view
    /// without rebuilding application state or laying out its children.
    pub fn hover_color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.hover_color = Some(color.into());
        self
    }

    /// Get the inner view
    pub fn inner(&self) -> &V {
        &self.inner
    }

    /// Get the background color
    pub fn background_color(&self) -> Color {
        self.color.current()
    }
}

impl<V: View + Clone> View for Background<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| {
                let mut render = BackgroundRenderObject::new(view.color.current());
                render.hover_color = view.hover_color.map(AdaptiveColor::current);
                render
            },
            |render, view| {
                render.update_colors(
                    view.color.current(),
                    view.hover_color.map(AdaptiveColor::current),
                    current_transaction().effective_animation(),
                )
            },
            |view| &view.inner,
        ))
    }

    fn listenables(&self) -> alloc::vec::Vec<&dyn crate::state::Listenable> {
        self.inner.listenables()
    }

    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        previous
            .as_any()
            .downcast_ref::<Self>()
            .is_some_and(|previous| {
                self.color == previous.color
                    && self.hover_color == previous.hover_color
                    && self.inner.is_unchanged_from(&previous.inner)
            })
    }


    fn content_consumes_safe_area(&self) -> bool {
        self.inner.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Background RenderObject
pub struct BackgroundRenderObject {
    color: Animated<Color>,
    hover_color: Option<Color>,
    hovered: bool,
    size: Size,
}

impl BackgroundRenderObject {
    /// Create a new BackgroundRenderObject
    pub fn new(color: Color) -> Self {
        Self {
            color: Animated::new(color),
            hover_color: None,
            hovered: false,
            size: Size::ZERO,
        }
    }

    /// Get the background color
    pub fn get_color(&self) -> Color {
        self.color.value()
    }

    fn update_colors(
        &mut self,
        color: Color,
        hover_color: Option<Color>,
        animation: Option<Animation>,
    ) -> UpdateResult {
        let changed = self.color.retarget(color, animation) || self.hover_color != hover_color;
        self.hover_color = hover_color;
        if changed {
            UpdateResult::Updated
        } else {
            UpdateResult::NoChange
        }
    }

    fn current_color(&self) -> Color {
        if self.hovered {
            self.hover_color.unwrap_or_else(|| self.color.value())
        } else {
            self.color.value()
        }
    }
}

impl RenderObject for BackgroundRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn takes_layout_of_child(&self) -> bool {
        true
    }

    fn update_needs_layout(&self) -> bool {
        false
    }

    fn update_needs_subtree_paint(&self) -> bool {
        false
    }

    fn has_visual_animation(&self) -> bool {
        self.color.is_active()
    }

    fn advance_visual_animation(&mut self, delta: Duration) -> bool {
        self.color.advance(delta)
    }

    fn finish_visual_animation(&mut self) -> bool {
        self.color.finish()
    }

    fn handle_event(&mut self, event: &Event, phase: Phase) -> bool {
        if self.hover_color.is_none() || !matches!(phase, Phase::Target | Phase::Bubble) {
            return false;
        }
        let hovered = match event {
            Event::Mouse(MouseEvent::Entered { .. }) => true,
            Event::Mouse(MouseEvent::Exited { .. }) => false,
            _ => return false,
        };
        let previous = self.current_color();
        self.hovered = hovered;
        self.current_color() != previous
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        // Background takes at least the minimum size
        let width = constraints.min_width.max(1.0);
        let height = constraints.min_height.max(1.0);

        self.size = Size { width, height };
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        let mut child_size = Size::ZERO;
        for child in children {
            let size = child.layout(constraints);
            child_size.width = child_size.width.max(size.width);
            child_size.height = child_size.height.max(size.height);
            child.set_position(Point::ZERO);
        }

        // A child can report zero on one unconstrained axis while retaining a
        // meaningful size on the other axis. Keep that meaningful dimension:
        // replacing the whole size with the fallback would, for example,
        // collapse a fixed-height fill-width view to one pixel during a stack's
        // measurement pass.
        self.size = constraints.constrain(Size {
            width: child_size.width.max(1.0),
            height: child_size.height.max(1.0),
        });
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, point: Point) -> bool {
        let bounds = crate::geometry::Rect {
            origin: Point::ZERO,
            size: self.size,
        };
        bounds.contains(point)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn render(&mut self) {
        // Modifier doesn't directly render - child handles its own rendering
    }

    fn paint(&self, ctx: &mut PaintContext, origin: Point) -> bool {
        ctx.fill_rect(Rect::new(origin, self.size), self.current_color());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::RenderingPipeline;
    use crate::state::State;
    use crate::view::ViewExt;
    use crate::views::{GridView, Spacer, Window};
    use alloc::rc::Rc;
    use core::cell::Cell;

    #[test]
    fn animated_base_color_preserves_instant_hover_and_only_repaints_itself() {
        let mut render = BackgroundRenderObject::new(Color::BLACK);
        let animation = Some(Animation::linear(Duration::from_secs(1)));
        assert!(!render.has_visual_animation());
        assert!(!render.update_needs_layout());
        assert!(!render.update_needs_subtree_paint());
        assert!(matches!(
            render.update_colors(Color::WHITE, Some(Color::RED), animation),
            UpdateResult::Updated
        ));
        assert_eq!(render.get_color(), Color::BLACK);
        assert!(render.advance_visual_animation(Duration::from_millis(250)));
        assert_eq!(render.current_color(), Color::gray(0.25));
        assert!(render.handle_event(
            &Event::Mouse(MouseEvent::Entered { x: 1.0, y: 1.0 }),
            Phase::Target
        ));
        assert_eq!(render.current_color(), Color::RED);
        assert!(matches!(
            render.update_colors(Color::WHITE, Some(Color::RED), None),
            UpdateResult::NoChange
        ));
        render.advance_visual_animation(Duration::from_millis(250));
        assert_eq!(render.get_color(), Color::gray(0.5));
        assert_eq!(render.current_color(), Color::RED);
        assert!(render.handle_event(
            &Event::Mouse(MouseEvent::Exited { x: -1.0, y: -1.0 }),
            Phase::Target
        ));
        assert_eq!(render.current_color(), Color::gray(0.5));

        // Interrupt the base transition from its displayed color.
        render.update_colors(Color::BLACK, Some(Color::RED), animation);
        assert_eq!(render.get_color(), Color::gray(0.5));
        render.advance_visual_animation(Duration::from_millis(500));
        assert_eq!(render.get_color(), Color::gray(0.25));
        assert!(render.finish_visual_animation());
        assert_eq!(render.get_color(), Color::BLACK);
        assert!(!render.has_visual_animation());
        assert!(!render.finish_visual_animation());
    }

    #[test]
    fn background_view_uses_transaction_policy_without_animating_initial_mount() {
        use crate::animation::{with_animation, without_animation};
        let animation = Animation::linear(Duration::from_secs(1));
        let mut element = with_animation(animation, || {
            Background::new(Spacer::new(), Color::BLACK).create_element()
        });
        assert!(!element.render_object().unwrap().has_visual_animation());
        with_animation(animation, || {
            element.update(&Background::new(Spacer::new(), Color::WHITE))
        });
        element
            .render_object_mut()
            .unwrap()
            .advance_visual_animation(Duration::from_millis(500));
        let render = element
            .render_object()
            .unwrap()
            .as_any()
            .downcast_ref::<BackgroundRenderObject>()
            .unwrap();
        assert_eq!(render.get_color(), Color::gray(0.5));
        without_animation(|| element.update(&Background::new(Spacer::new(), Color::RED)));
        let render = element
            .render_object()
            .unwrap()
            .as_any()
            .downcast_ref::<BackgroundRenderObject>()
            .unwrap();
        assert_eq!(render.get_color(), Color::RED);
        assert!(!render.has_visual_animation());
    }

    #[test]
    fn preserves_the_nonzero_child_axis_during_loose_measurement() {
        let mut element = Background::new(Spacer::new().frame(f32::INFINITY, 450.0), Color::WHITE)
            .create_element();

        let size = element.layout(LayoutConstraints::new(0.0, f32::INFINITY, 0.0, 564.0));

        assert_eq!(size, Size::new(1.0, 450.0));
    }

    #[test]
    fn hover_repaints_cells_without_rebuilding_the_grid() {
        let builds = Rc::new(Cell::new(0));
        let count = builds.clone();
        let grid = GridView::new(
            State::new((0..200).collect::<alloc::vec::Vec<_>>()),
            State::new(None),
            4,
            60.0,
            move |_, _: i32, _| {
                count.set(count.get() + 1);
                Spacer::new()
                    .frame(f32::INFINITY, 60.0)
                    .background(Color::BLACK)
                    .hover_color(Color::WHITE)
            },
        )
        .spacing(0.0);
        let root = Window::new("hover", grid)
            .decorated(false)
            .size(Size::new(400.0, 300.0));
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(root.create_element());
        pipeline.layout_initial();
        pipeline.render_with_damage().unwrap();
        let initial_builds = builds.get();
        assert!(
            initial_builds > 0 && initial_builds < 200,
            "grid must remain virtualized"
        );

        for (x, expected_bounds) in [(20.0, (0, 0, 100, 60)), (120.0, (0, 0, 200, 60))] {
            pipeline.handle_event(&Event::Mouse(MouseEvent::Moved { x, y: 20.0 }));
            let (buffer, damage) = pipeline.render_with_damage().expect("hover color changes");
            assert_eq!(buffer.get_pixel(x as u32, 20), Some(Color::WHITE.to_bgra()));
            if x > 100.0 {
                assert_eq!(buffer.get_pixel(20, 20), Some(Color::BLACK.to_bgra()));
            }
            let damage = damage.expect("hover damage stays local");
            assert!(!damage.is_empty());
            assert!(
                damage.iter().all(|&(dx, dy, w, h)| {
                    dx >= expected_bounds.0
                        && dy >= expected_bounds.1
                        && dx + w <= expected_bounds.2
                        && dy + h <= expected_bounds.3
                }),
                "only the old and new cells need paint: {damage:?}"
            );
            assert_eq!(
                builds.get(),
                initial_builds,
                "hover must not rebuild any grid cells"
            );
            pipeline.handle_event(&Event::Mouse(MouseEvent::Moved {
                x: x + 1.0,
                y: 21.0,
            }));
            assert!(
                !pipeline.has_dirty(),
                "motion inside one cell changes no pixels"
            );
        }
        pipeline.handle_event(&Event::Mouse(MouseEvent::Exited { x: -1.0, y: -1.0 }));
        assert!(
            pipeline.render_with_damage().is_some(),
            "exit must clear the hover"
        );
        assert_eq!(builds.get(), initial_builds);
    }

    #[test]
    fn changing_background_style_preserves_pointer_hover() {
        let view = Spacer::new()
            .frame(30.0, 30.0)
            .background(Color::BLACK)
            .hover_color(Color::WHITE);
        let mut element = view.create_element();
        element.layout(LayoutConstraints::tight(30.0, 30.0));
        element.handle_event(
            &Event::Mouse(MouseEvent::Entered { x: 1.0, y: 1.0 }),
            Phase::Target,
        );
        let updated = Spacer::new()
            .frame(30.0, 30.0)
            .background(Color::BLACK)
            .hover_color(Color::RED);
        element.update(&updated);
        let render = element
            .render_object()
            .unwrap()
            .as_any()
            .downcast_ref::<BackgroundRenderObject>()
            .unwrap();
        assert_eq!(render.current_color(), Color::RED);
        element.handle_event(
            &Event::Mouse(MouseEvent::Exited { x: -1.0, y: -1.0 }),
            Phase::Target,
        );
        let render = element
            .render_object()
            .unwrap()
            .as_any()
            .downcast_ref::<BackgroundRenderObject>()
            .unwrap();
        assert_eq!(render.current_color(), Color::BLACK);
    }
}
