//! Scroll bars are painted when they show, hide or move, and only then: a frame
//! that paints what changed has the pixels of one that paints everything.

use scarlet_ui_core::pipeline::RenderingPipeline;
use scarlet_ui_core::prelude::*;
use scarlet_ui_core::renderer::PresentedFrame;
use std::time::Duration;

struct Host {
    pipeline: RenderingPipeline,
    shown: Vec<u32>,
}

impl Host {
    fn new(content: AnyView) -> Self {
        let mut pipeline = RenderingPipeline::new();
        let window = Window::new("Bars", content).decorated(false);
        pipeline.set_root(window.size(Size::new(300.0, 200.0)).create_element());
        pipeline.layout_initial();
        let shown = Vec::new();
        let mut host = Self { pipeline, shown };
        host.frame();
        host
    }

    fn snapshot(&mut self) -> Option<Vec<u32>> {
        match self.pipeline.render_for_present().unwrap() {
            PresentedFrame::Cpu { buffer, .. } => Some(buffer.as_slice().to_vec()),
            _ => None,
        }
    }

    /// Returns how many pixels changed.
    fn frame(&mut self) -> usize {
        let before = std::mem::take(&mut self.shown);
        self.shown = self.snapshot().unwrap_or_else(|| before.clone());
        self.pipeline.request_redraw();
        let whole = self.snapshot().unwrap();
        let different = |a: &[u32], b: &[u32]| a.iter().zip(b).filter(|(a, b)| a != b).count();
        assert_eq!(different(&self.shown, &whole), 0, "wrong pixels");
        different(&self.shown, &before)
    }

    fn mouse(&mut self, event: MouseEvent) -> usize {
        self.pipeline.handle_event(&Event::Mouse(event));
        self.frame()
    }

    fn advance(&mut self, milliseconds: u64) -> usize {
        let elapsed = Duration::from_millis(milliseconds);
        self.pipeline.advance_animations(elapsed);
        self.frame()
    }
}

fn rows() -> ScrollView<impl View + Clone> {
    let rows = (0..8).map(|id| {
        let row = Rectangle::new().fill(if id % 2 == 0 {
            Color::BLUE
        } else {
            Color::GREEN
        });
        row.frame(130.0, 38.0).draggable(id)
    });
    ScrollView::new(VStack::new(rows.collect::<Vec<_>>()).spacing(5.0))
}

#[test]
fn a_drag_at_the_end_of_the_content_shows_no_bar() {
    let mut host = Host::new(AnyView::new(rows().frame(200.0, 120.0)));
    let (button, x) = (MouseButton::Left, 60.0);
    host.mouse(MouseEvent::ButtonPressed {
        button,
        x,
        y: 60.0,
        click_count: 1,
    });
    // At the top there is nothing to scroll to. The row that was picked up
    // grows for a moment, and then nothing changes any more.
    assert!(host.mouse(MouseEvent::Moved { x, y: 4.0 }) > 0);
    for _ in 0..15 {
        host.advance(40);
    }
    for _ in 0..4 {
        assert_eq!(host.advance(40), 0);
    }
    // Only what is dragged is painted now, which is not where the bar is.
    host.mouse(MouseEvent::Moved { x: 66.0, y: 5.0 });
    // At the bottom edge the content moves, and the bar with it.
    host.mouse(MouseEvent::Moved { x, y: 116.0 });
    assert!(host.advance(40) > 0);
    for _ in 0..100 {
        host.advance(40);
    }
    host.mouse(MouseEvent::ButtonReleased {
        button,
        x,
        y: 116.0,
        click_count: 1,
    });
    host.advance(1000);
}

#[test]
fn a_bar_moves_with_the_content_while_it_glides() {
    for has_glass in [false, true] {
        let list = AnyView::new(rows().frame(200.0, 120.0));
        let content = if has_glass {
            let glass = Rectangle::new().fill(Color::RED).frame(20.0, 10.0);
            let glass = glass.padding(8.0).glass(GlassMaterial::regular());
            AnyView::new(HStack::new((list, glass)))
        } else {
            list
        };
        let mut host = Host::new(content);
        for delta_y in [-1.0, -1.0, 1.0] {
            host.mouse(MouseEvent::Wheel {
                x: 60.0,
                y: 60.0,
                delta_x: 0.0,
                delta_y,
                phase: WheelPhase::Moved,
                source: ScrollSource::Notches,
            });
            let changed: usize = (0..60).map(|_| host.advance(5)).sum();
            assert!(changed > 0);
        }
    }
}
