//! Outlines are one even line, whatever is inside them.

use scarlet_ui_core::{pipeline::RenderingPipeline, prelude::*};

const SCALES: [u32; 4] = [1000, 1500, 2000, 3000];

fn drawn(view: impl View + Clone, size: Size, scale: u32) -> impl Fn(f32, f32) -> u32 {
    let window = Window::new("Outline", view)
        .decorated(false)
        .shadow(false)
        .corner_radius(0.0)
        .background_color(Color::WHITE)
        .size(size);
    let mut pipeline = RenderingPipeline::new();
    pipeline.set_scale_milli(scale);
    pipeline.set_root(window.create_element());
    pipeline.layout_initial();
    let pixels = pipeline.render().unwrap().clone();
    pipeline.teardown();
    // Takes places in pixels, from the right and the bottom if negative.
    move |x, y| {
        let from = |at: f32, end: u32| {
            if at < 0.0 {
                (end as f32 + at) as u32
            } else {
                at as u32
            }
        };
        pixels
            .get_pixel(from(x, pixels.width()), from(y, pixels.height()))
            .unwrap()
    }
}

/// An opaque bar, or one that leaves the glass visible, above other content.
fn pane(bar: Color, content: Color) -> TabPane<impl View + Clone, impl View + Clone> {
    let fill = |color| Rectangle::new().fill(color);
    TabPane::new(fill(bar).frame(f32::INFINITY, 40.0), fill(content))
}

#[test]
fn the_outline_of_framed_glass_does_not_depend_on_what_is_inside() {
    let size = Size::new(160.0, 120.0);
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let line = match scheme {
            ColorScheme::Dark => ColorPalette::dark(),
            _ => ColorPalette::light(),
        }
        .divider()
        .to_bgra();
        for (bar, content) in [
            (Color::TRANSPARENT, Color::WHITE),
            (Color::TRANSPARENT, Color::BLACK),
            (Color::rgb(0, 90, 200), Color::TRANSPARENT),
            (Color::TRANSPARENT, Color::TRANSPARENT),
        ] {
            for scale in SCALES {
                let pixel = drawn(pane(bar, content).color_scheme(scheme), size, scale);
                let factor = scale as f32 / 1000.0;
                // Beside the bar, beside the content, and above and below them.
                for (x, y) in [
                    (0.0, 30.0 * factor),
                    (0.0, 80.0 * factor),
                    (-1.0, 30.0 * factor),
                    (-1.0, 80.0 * factor),
                    (80.0 * factor, 0.0),
                    (80.0 * factor, -1.0),
                ] {
                    assert_eq!(
                        pixel(x, y),
                        line,
                        "{scheme:?} {bar:?} {content:?} {scale} at ({x}, {y})"
                    );
                }
            }
        }
    }
}
