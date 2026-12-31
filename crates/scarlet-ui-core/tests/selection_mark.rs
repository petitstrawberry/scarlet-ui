//! A held mark in every quality of the glass, drawn in part after part, and
//! compared with a window that is drawn at once. This is a program of its own,
//! as the quality counts for all windows.
use core::time::Duration;
use scarlet_ui_core::glass::{GlassLens, GlassQuality, set_glass_lens, set_glass_quality};
use scarlet_ui_core::{
    event::*, generate_state_id, pipeline::RenderingPipeline, prelude::*, renderer::PresentedFrame,
};

const SIZE: u32 = 260;

fn state(value: i32) -> State<i32> {
    State::new(generate_state_id(), value)
}

fn page(mark: &State<i32>, picker: &State<i32>) -> impl View + Clone + use<> {
    let item = |value: i32, width: f32| {
        Rectangle::new()
            .fill(Color::rgb(40, 120, 200))
            .frame(width * 0.5, 8.0)
            .padding(12.0)
            .selection_item(value)
    };
    let items = HStack::new((item(1, 40.0), item(2, 60.0), item(3, 90.0)));
    let options = [(1, "One"), (2, "Two"), (3, "Three")];
    let picker = Picker::new(picker.clone()).options(options);
    VStack::new((
        Text::new("Above"),
        items.spacing(4.0).selection_mark(mark.clone()),
        Text::new("Between"),
        picker.style(PickerStyle::Segmented).frame_width(210.0),
        Text::new("Below"),
    ))
    .spacing(8.0)
    .padding(18.0)
}

struct Host(RenderingPipeline, Vec<u32>);

impl Host {
    fn new(view: impl View + Clone + 'static, scale: u32) -> Self {
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_scale_milli(scale);
        let window = Window::new("Test", view).decorated(false);
        let size = Size::new(SIZE as f32, SIZE as f32);
        pipeline.set_root(window.size(size).create_element());
        pipeline.layout_initial();
        let mut host = Self(pipeline, Vec::new());
        host.frame();
        host
    }

    /// Present only what has changed.
    fn frame(&mut self) {
        if let PresentedFrame::Cpu { buffer, .. } = self.0.render_for_present().unwrap() {
            let places =
                (0..buffer.height()).flat_map(|y| (0..buffer.width()).map(move |x| (x, y)));
            self.1 = places
                .map(|(x, y)| buffer.get_pixel(x, y).unwrap())
                .collect();
        }
    }

    fn play(&mut self, frames: usize) {
        for _ in 0..frames {
            self.0.advance_visual_animations(Duration::from_millis(16));
            self.frame();
        }
    }

    fn send(&mut self, event: MouseEvent) {
        self.0.handle_event(&Event::Mouse(event));
        self.frame();
    }

    fn drag(&mut self, from: Point, to: Point) {
        let (button, click_count) = (MouseButton::Left, 1);
        let (Point { x, y }, end) = (from, to);
        self.send(MouseEvent::Moved { x, y });
        self.send(MouseEvent::ButtonPressed {
            button,
            x,
            y,
            click_count,
        });
        self.play(4);
        for step in 1..=7 {
            let x = x + (end.x - x) * step as f32 / 7.0;
            self.send(MouseEvent::Moved { x, y });
            self.play(1);
        }
        self.play(40);
        let Point { x, y } = to;
        self.send(MouseEvent::ButtonReleased {
            button,
            x,
            y,
            click_count,
        });
        for _ in 0..200 {
            if !self.0.has_visual_animation() {
                break;
            }
            self.play(1);
        }
        assert!(!self.0.has_visual_animation());
        self.send(MouseEvent::Moved { x: 1.0, y: 1.0 });
        self.play(60);
    }

    fn middle(&self, index: usize) -> Point {
        let tree = self.0.accessibility_tree();
        let role = AccessibilityRole::RadioButton;
        let mut nodes = tree
            .nodes
            .iter()
            .filter(|node| node.properties.role == role);
        nodes.nth(index).unwrap().bounds.center()
    }
}

#[test]
fn a_drag_leaves_no_old_pixels_in_any_quality_and_scale() {
    use {GlassLens::*, GlassQuality::*};
    for (quality, lens, scale) in [
        (TintOnly, Drop, 1500),
        (Frosted, Drop, 1500),
        (Refractive, Drop, 1500),
        (Refractive, Drop, 2000),
        (Refractive, SoapBubble, 1000),
    ] {
        set_glass_quality(quality);
        set_glass_lens(lens);
        let (mark, picker) = (state(1), state(3));
        let mut host = Host::new(page(&mark, &picker), scale);
        host.drag(host.middle(0), host.middle(2));
        host.drag(host.middle(5), host.middle(3));
        let name = format!("{quality:?}, {lens:?}, {scale}");
        assert_eq!((mark.get(), picker.get()), (3, 1), "{name}");
        let mut fresh = Host::new(page(&mark, &picker), scale);
        fresh.send(MouseEvent::Moved { x: 1.0, y: 1.0 });
        fresh.play(60);
        let other = (host.1.iter().zip(&fresh.1)).filter(|(a, b)| a != b);
        assert_eq!(other.count(), 0, "{name}: not the pixels of a new window");
    }
}
