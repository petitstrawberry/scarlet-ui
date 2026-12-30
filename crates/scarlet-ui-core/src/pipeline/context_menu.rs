//! Window-local context menu state shared by every backend.
use crate::accessibility::AccessibilityPart;
use crate::element::ElementRenderObject;
use crate::environment::Values;
use crate::event::{Event, FocusEvent, KeyCode, KeyEvent, MouseButton, MouseEvent};
use crate::geometry::{Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::views::menu::MenuRenderObject;
use crate::views::motion::Reveal;
use crate::views::{Menu, MenuAction};
use alloc::vec::Vec;
use core::time::Duration;

pub(super) struct ContextMenuPopup {
    menu: Menu,
    renderer: MenuRenderObject,
    origin: Point,
    reveal: Reveal,
    viewport: Size,
    environment: Values,
    pressed: Option<usize>,
}
impl ContextMenuPopup {
    pub fn new(menu: Menu, point: Point, viewport: Size, environment: Values) -> Self {
        let scope = environment.enter();
        let renderer = menu.popup_renderer(viewport.width);
        drop(scope);
        let size = renderer.size();
        let origin = Point::new(
            point.x.max(0.0).min((viewport.width - size.width).max(0.0)),
            point
                .y
                .max(0.0)
                .min((viewport.height - size.height).max(0.0)),
        );
        let mut reveal = Reveal::new(false);
        reveal.set_open(true, true);
        Self {
            menu,
            renderer,
            origin,
            reveal,
            viewport,
            environment,
            pressed: None,
        }
    }
    pub fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>) {
        let _scope = self.environment.enter();
        if self.reveal.is_moving() {
            self.renderer.paint_revealed(ctx, self.origin, &self.reveal);
        } else {
            self.renderer.paint(ctx, self.origin);
        }
    }
    /// Fade away. It takes no input any more.
    pub fn close(&mut self) {
        self.reveal.set_open(false, true);
    }
    pub fn is_visible(&self) -> bool {
        self.reveal.is_visible()
    }
    pub fn is_moving(&self) -> bool {
        self.reveal.is_moving()
    }
    /// Return what has to be painted again, if anything.
    pub fn advance(&mut self, elapsed: Option<Duration>) -> Option<Rect> {
        let full = Rect::new(self.origin, self.renderer.size());
        if !self.reveal.advance(elapsed) {
            return None;
        }
        let shadow = self.renderer.paint_outsets();
        Some(Rect::from_xywh(
            full.left() - shadow.left,
            full.top() - shadow.top,
            full.size.width + shadow.left + shadow.right,
            full.size.height + shadow.top + shadow.bottom,
        ))
    }
    #[allow(deprecated)]
    pub fn composite(&mut self, buffer: &mut crate::buffer::Buffer) {
        self.renderer
            .layout(crate::element::LayoutConstraints::unconstrained());
        let scope = self.environment.enter();
        self.renderer.render();
        drop(scope);
        if let Some(source) = self.renderer.get_buffer() {
            let (x, y) = (self.origin.x as i32, self.origin.y as i32);
            buffer.composite(source, x, y, self.reveal.opacity());
        }
    }
    fn actionable(&self, index: usize) -> bool {
        self.menu
            .items()
            .get(index)
            .is_some_and(|item| item.enabled_value() && item.action_value() == MenuAction::Item)
    }
    fn hit(&self, x: f32, y: f32) -> Option<usize> {
        self.renderer
            .hit_test(x - self.origin.x, y - self.origin.y)
            .filter(|index| self.actionable(*index))
    }
    /// The popup as it is drawn, for assistive technology.
    pub fn accessibility(&self) -> (Rect, Vec<AccessibilityPart>) {
        let place = |rect: Rect| {
            Rect::new(
                Point::new(self.origin.x + rect.origin.x, self.origin.y + rect.origin.y),
                rect.size,
            )
        };
        let mut items = crate::element::accessibility::menu_parts(&self.renderer);
        for item in &mut items {
            item.bounds = place(item.bounds);
        }
        (place(Rect::new(Point::ZERO, self.renderer.size())), items)
    }
    pub fn highlighted(&self) -> Option<usize> {
        self.renderer.hovered()
    }
    /// Invoke an item. Returns false when it cannot be chosen.
    pub fn choose(&self, index: usize) -> bool {
        let actionable = self.actionable(index);
        if actionable {
            self.renderer.invoke_item(index);
        }
        actionable
    }
    /// Returns (consume event, dismiss popup).
    pub fn handle(&mut self, event: &Event) -> (bool, bool) {
        match event {
            Event::Mouse(MouseEvent::Moved { x, y }) => {
                self.renderer.set_hovered(self.hit(*x, *y));
                (true, false)
            }
            Event::Mouse(MouseEvent::ButtonPressed { button, x, y, .. }) => {
                self.pressed = self.hit(*x, *y);
                (
                    true,
                    *button != MouseButton::Left
                        || self
                            .renderer
                            .hit_test(*x - self.origin.x, *y - self.origin.y)
                            .is_none(),
                )
            }
            Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x,
                y,
                ..
            }) => {
                if let Some(index) = self.hit(*x, *y)
                    && self.pressed == Some(index)
                {
                    self.renderer.invoke_item(index);
                    return (true, true);
                }
                self.pressed = None;
                (true, false)
            }
            Event::Mouse(MouseEvent::ButtonReleased { .. }) => (true, false),
            Event::Keyboard(KeyEvent::Pressed { keycode, .. }) => {
                match keycode {
                    KeyCode::Escape | KeyCode::Tab => return (true, true),
                    KeyCode::Enter => {
                        if let Some(index) = self.renderer.hovered() {
                            self.renderer.invoke_item(index);
                            return (true, true);
                        }
                    }
                    KeyCode::Up | KeyCode::Down => {
                        let len = self.menu.items().len();
                        let start =
                            self.renderer
                                .hovered()
                                .unwrap_or(if *keycode == KeyCode::Down {
                                    len.saturating_sub(1)
                                } else {
                                    0
                                });
                        for step in 1..=len {
                            let index = if *keycode == KeyCode::Down {
                                (start + step) % len
                            } else {
                                (start + len - step) % len
                            };
                            if self.actionable(index) {
                                self.renderer.set_hovered(Some(index));
                                break;
                            }
                        }
                    }
                    _ => {}
                }
                (true, false)
            }
            Event::Focus(FocusEvent::Lost) | Event::WindowSuspendedChanged { suspended: true } => {
                (false, true)
            }
            Event::Resize { width, height } => (
                false,
                self.viewport != Size::new(*width as f32, *height as f32),
            ),
            // The popup owns pointer input until explicit dismissal. Trackpad
            // momentum and the trailing zero-delta/end packet must not close
            // a menu just opened with a two-finger secondary click.
            Event::Mouse(MouseEvent::Wheel { .. }) => (true, false),
            Event::TextInputCommit { .. }
            | Event::TextInputPreedit { .. }
            | Event::TextInputSelection { .. }
            | Event::TextInputDeleteSurroundingText { .. }
            | Event::TextInputDone { .. }
            | Event::TextInputReveal { .. }
            | Event::Keyboard(_)
            | Event::Mouse(_)
            | Event::TouchFrame(_)
            | Event::Touch(_) => (true, false),
            _ => (false, false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::KeyModifiers;
    use crate::views::MenuItemContent;
    use alloc::{rc::Rc, vec};
    use core::cell::Cell;
    fn press(keycode: KeyCode) -> Event {
        Event::Keyboard(KeyEvent::Pressed {
            keycode,
            modifiers: KeyModifiers::default(),
        })
    }
    #[test]
    fn keyboard_skips_disabled_and_separators_and_activates_once() {
        let calls = Rc::new(Cell::new(0));
        let count = calls.clone();
        let mut popup = ContextMenuPopup::new(
            Menu::new(vec![
                MenuItemContent::new("Disabled").enabled(false),
                MenuItemContent::separator(),
                MenuItemContent::new("Run").callback(move || count.set(count.get() + 1)),
            ]),
            Point::ZERO,
            Size::new(400.0, 400.0),
            Values::default(),
        );
        assert_eq!(popup.handle(&press(KeyCode::Down)), (true, false));
        assert_eq!(popup.renderer.hovered(), Some(2));
        assert_eq!(popup.handle(&press(KeyCode::Enter)), (true, true));
        assert_eq!(calls.get(), 1);
    }
    #[test]
    fn modal_popup_blocks_ime_edits_and_closes_on_suspension() {
        let mut popup = ContextMenuPopup::new(
            Menu::new(vec![MenuItemContent::new("Run")]),
            Point::ZERO,
            Size::new(300.0, 200.0),
            Values::default(),
        );
        assert_eq!(
            popup.handle(&Event::TextInputSelection {
                cursor_byte: 2,
                anchor_byte: 0
            }),
            (true, false)
        );
        assert_eq!(
            popup.handle(&Event::TextInputCommit {
                context_id: 1,
                serial: 1,
                text: "ignored".into()
            }),
            (true, false)
        );
        assert_eq!(
            popup.handle(&Event::WindowSuspendedChanged { suspended: true }),
            (false, true)
        );
    }

    #[test]
    fn wheel_packets_do_not_dismiss_popup() {
        use crate::event::{ScrollSource, WheelPhase};
        let mut popup = ContextMenuPopup::new(
            Menu::new(vec![MenuItemContent::new("Run")]),
            Point::ZERO,
            Size::new(300., 200.),
            Values::default(),
        );
        for phase in [
            WheelPhase::Started,
            WheelPhase::Moved,
            WheelPhase::Ended,
            WheelPhase::Cancelled,
        ] {
            for delta in [0.0, 1.0, -40.0] {
                assert_eq!(
                    popup.handle(&Event::Mouse(MouseEvent::Wheel {
                        x: 10.0,
                        y: 10.0,
                        delta_x: 0.0,
                        delta_y: delta,
                        phase,
                        source: ScrollSource::Trackpad,
                    })),
                    (true, false)
                );
            }
        }
        assert_eq!(popup.handle(&press(KeyCode::Escape)), (true, true));
    }

    #[test]
    fn clamps_bottom_right_and_dismisses_without_activation() {
        let mut popup = ContextMenuPopup::new(
            Menu::new(vec![MenuItemContent::new("Run")]),
            Point::new(399.0, 299.0),
            Size::new(400.0, 300.0),
            Values::default(),
        );
        assert!(popup.origin.x + popup.renderer.size().width <= 400.0);
        assert!(popup.origin.y + popup.renderer.size().height <= 300.0);
        assert_eq!(
            popup.handle(&Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x: 0.0,
                y: 0.0,
                click_count: 1
            })),
            (true, true)
        );
        assert_eq!(popup.handle(&press(KeyCode::Escape)), (true, true));
    }
    #[test]
    fn release_without_press_does_not_activate() {
        let calls = Rc::new(Cell::new(0));
        let count = calls.clone();
        let mut popup = ContextMenuPopup::new(
            Menu::new(vec![
                MenuItemContent::new("Run").callback(move || count.set(count.get() + 1)),
            ]),
            Point::ZERO,
            Size::new(400.0, 400.0),
            Values::default(),
        );
        assert_eq!(
            popup.handle(&Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: 20.0,
                y: 15.0,
                click_count: 1
            })),
            (true, false)
        );
        assert_eq!(calls.get(), 0);
        popup.handle(&Event::Mouse(MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x: 20.0,
            y: 15.0,
            click_count: 1,
        }));
        assert_eq!(
            popup.handle(&Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: 20.0,
                y: 15.0,
                click_count: 1
            })),
            (true, true)
        );
        assert_eq!(calls.get(), 1);
    }
}

#[cfg(test)]
mod integration_tests {
    use super::super::RenderingPipeline;
    use super::*;
    use crate::Color;
    use crate::view::{View, ViewExt};
    use crate::views::{MenuItemContent, Rectangle};
    use alloc::vec;
    #[test]
    fn popup_paints_above_scene_and_dismissal_repairs_pixels() {
        for paint in [false, true] {
            let mut pipeline = RenderingPipeline::new();
            pipeline.set_paint_enabled(paint);
            pipeline.set_root(
                Rectangle::new()
                    .fill(Color::BLUE)
                    .frame(300.0, 180.0)
                    .create_element(),
            );
            pipeline.layout_initial();
            pipeline.resize(Size::new(300.0, 180.0));
            let before = pipeline.render().expect("CPU frame").as_slice().to_vec();
            pipeline.open_context_menu_at(
                Menu::new(vec![MenuItemContent::new("Command")]),
                Point::new(10.0, 10.0),
            );
            let opened = pipeline.render().expect("open frame").as_slice().to_vec();
            assert!(opened != before, "popup should paint, paint={paint}");
            pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed {
                keycode: KeyCode::Escape,
                modifiers: crate::event::KeyModifiers::default(),
            }));
            assert!(!pipeline.context_menu_is_open());
            pipeline.advance_visual_animations(Duration::from_secs(1));
            assert!(!pipeline.has_visual_animation());
            let closed = pipeline.render().expect("closed frame").as_slice().to_vec();
            let mismatch = closed.iter().zip(&before).position(|(a, b)| a != b);
            assert_eq!(closed.len(), before.len());
            assert!(
                mismatch.is_none(),
                "dismissal repairs popup pixels, paint={paint}, first mismatch={mismatch:?}"
            );
        }
    }

    #[test]
    fn unchanged_resize_and_background_repaint_keep_popup_open() {
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Rectangle::new()
                .fill(Color::BLUE)
                .frame(300., 180.)
                .create_element(),
        );
        pipeline.layout_initial();
        pipeline.resize(Size::new(300., 180.));
        pipeline.render();
        pipeline.open_context_menu_at(
            Menu::new(vec![MenuItemContent::new("Run")]),
            Point::new(10., 10.),
        );
        pipeline.render();
        pipeline.resize(Size::new(300., 180.));
        pipeline.handle_event(&Event::Resize {
            width: 300,
            height: 180,
        });
        pipeline.render();
        assert!(pipeline.context_menu_is_open());
        pipeline.request_redraw();
        pipeline.render();
        assert!(pipeline.context_menu_is_open());
        pipeline.resize(Size::new(280., 180.));
        assert!(!pipeline.context_menu_is_open());
        pipeline.teardown();
    }

    #[test]
    fn modifier_opens_pipeline_menu_and_consumes_dismissal_click_pair() {
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Rectangle::new()
                .fill(Color::BLUE)
                .frame(100.0, 100.0)
                .context_menu(Menu::new(vec![MenuItemContent::new("Custom")]))
                .create_element(),
        );
        pipeline.layout_initial();
        assert!(
            pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Right,
                x: 20.0,
                y: 20.0,
                click_count: 1
            }))
        );
        assert!(pipeline.context_menu.is_some());
        assert!(
            pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x: -1.0,
                y: -1.0,
                click_count: 1
            }))
        );
        assert!(pipeline.context_menu.is_none());
        assert!(
            pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: -1.0,
                y: -1.0,
                click_count: 1
            }))
        );
        assert!(!pipeline.context_menu_swallow_release);
    }

    #[test]
    fn the_closest_menu_opens() {
        let menu = |title| Menu::new(vec![MenuItemContent::new(title)]);
        let inner = Rectangle::new().fill(Color::BLUE).frame(100., 100.);
        let view = inner.context_menu(menu("Inner")).padding(50.0);
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(view.context_menu(menu("Outer")).create_element());
        pipeline.layout_initial();
        for (at, title) in [(60, "Inner"), (10, "Outer")] {
            pipeline.handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Right,
                x: at as f32,
                y: at as f32,
                click_count: 1,
            }));
            assert!(pipeline.context_menu_is_open());
            let nodes = pipeline.accessibility_tree().nodes;
            assert!(nodes.iter().any(|node| node.properties.label == title));
            pipeline.close_context_menu();
        }
    }

    fn window() -> RenderingPipeline {
        let mut pipeline = RenderingPipeline::new();
        let blue = Rectangle::new().fill(Color::BLUE);
        pipeline.set_root(blue.frame(300., 200.).create_element());
        pipeline.layout_initial();
        pipeline.resize(Size::new(300., 200.));
        pipeline.render();
        pipeline
    }

    fn open(pipeline: &mut RenderingPipeline) {
        let menu = Menu::new(vec![MenuItemContent::new("Run")]);
        pipeline.open_context_menu_at(menu, Point::new(80., 60.));
    }

    /// Present, and check that nothing old is left. Return the pixels and
    /// whether only a part was drawn.
    fn frame(pipeline: &mut RenderingPipeline) -> (Vec<u8>, bool) {
        let (buffer, damage) = pipeline.render_with_damage().expect("a frame");
        let is_partial = damage.is_some_and(|damage| {
            assert!(!damage.is_empty());
            damage.iter().map(|rect| rect.2 * rect.3).sum::<u32>() < 300 * 200
        });
        let part = buffer.data().to_vec();
        pipeline.request_redraw();
        let whole = pipeline.render().unwrap().data().to_vec();
        assert!(part == whole, "something old is left");
        (part, is_partial)
    }

    #[test]
    fn a_menu_grows_and_fades_and_only_its_place_is_drawn() {
        let mut pipeline = window();
        let empty = frame_after_redraw(&mut pipeline);
        open(&mut pipeline);
        let first = frame(&mut pipeline).0;
        assert!(first != empty, "the first frame shows it");
        let mut last = first;
        while pipeline.has_visual_animation() {
            pipeline.advance_visual_animations(Duration::from_millis(40));
            let (next, is_partial) = frame(&mut pipeline);
            assert!(is_partial && next != last);
            last = next;
        }
        let mut still = window();
        crate::without_animation(|| open(&mut still));
        assert!(!still.has_visual_animation());
        assert!(last == frame_after_redraw(&mut still));

        pipeline.handle_event(&Event::Keyboard(KeyEvent::Pressed {
            keycode: KeyCode::Escape,
            modifiers: crate::event::KeyModifiers::default(),
        }));
        assert!(!pipeline.context_menu_is_open());
        let leaving = frame(&mut pipeline).0;
        assert!(leaving != last && leaving != empty);
        // It is only a picture. Another one can open meanwhile.
        open(&mut pipeline);
        assert!(pipeline.context_menu_is_open());
        frame(&mut pipeline);
        crate::without_animation(|| pipeline.close_context_menu());
        pipeline.advance_visual_animations(Duration::from_secs(1));
        assert!(frame_after_redraw(&mut pipeline) == empty);
        assert!(!pipeline.has_visual_animation() && !pipeline.has_dirty());
    }

    #[test]
    fn a_menu_leaves_nothing_behind_when_something_scrolls_as_it_ends() {
        use crate::event::{ScrollSource, WheelPhase};
        use crate::views::{ScrollView, ScrollbarVisibility};
        let mut pipeline = RenderingPipeline::new();
        let content = Rectangle::new().fill(Color::RED).frame(300., 2_000.);
        let view = crate::vstack! {
            Rectangle::new().fill(Color::BLUE).frame(300., 100.),
            ScrollView::new(content)
                .content_size(300., 2_000.)
                .wheel_sensitivity(1.)
                .scrollbar_visibility(ScrollbarVisibility::Never)
                .frame(300., 100.),
        };
        pipeline.set_root(view.spacing(0.).create_element());
        pipeline.layout_initial();
        pipeline.resize(Size::new(300., 200.));
        pipeline.render();
        // Partly above what scrolls.
        open(&mut pipeline);
        pipeline.advance_visual_animations(Duration::from_secs(1));
        frame(&mut pipeline);
        pipeline.close_context_menu();
        frame(&mut pipeline);

        pipeline.advance_visual_animations(Duration::from_secs(1));
        assert!(!pipeline.has_visual_animation());
        pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -40.0,
            x: 10.0,
            y: 190.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Wheel,
        }));
        assert!(frame(&mut pipeline).1);
    }

    fn frame_after_redraw(pipeline: &mut RenderingPipeline) -> Vec<u8> {
        pipeline.request_redraw();
        pipeline.render().unwrap().data().to_vec()
    }
}
