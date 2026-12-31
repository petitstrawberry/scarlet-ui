//! Outlines are one even line, whatever is inside them.

use scarlet_ui_core::{MarkdownView, pipeline::RenderingPipeline, prelude::*};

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

#[test]
fn a_border_hides_the_edge_of_what_it_goes_around() {
    let view = Rectangle::new()
        .fill(Color::RED)
        .corner_radius(12.0)
        .border(1.0, Color::WHITE);
    let pixel = drawn(view, Size::new(40.0, 40.0), 2000);
    // The outermost pixels along a corner, whose center is at 24 by 24.
    for y in 0..24 {
        for x in 0..24 {
            let (dx, dy) = (24.0 - x as f32 - 0.5, 24.0 - y as f32 - 0.5);
            if (dx * dx + dy * dy).sqrt() > 23.7 {
                let found = pixel(x as f32, y as f32);
                assert!(found & 0xff >= 253, "at ({x}, {y}): {found:08x}");
            }
        }
    }
}

#[test]
fn the_title_of_a_table_fills_its_corners_and_its_lines_end_at_the_outline() {
    let table = MarkdownView::new("| A | B |\n|---|---|\n| 1 | 2 |\n");
    let pixel = drawn(table, Size::new(200.0, 100.0), 2000);
    let white = Color::WHITE.to_bgra();
    // Down along the outline, then beside it.
    let outline = pixel(0.0, 24.0);
    assert_ne!(outline, white);
    let title = pixel(8.0, 24.0);
    assert_ne!(title, white);
    let end = (24..200)
        .find(|y| pixel(3.0, *y as f32) != title)
        .expect("the line below the title");
    for y in 24..end {
        assert_eq!(pixel(0.0, y as f32), outline, "at {y}");
    }
    let line = pixel(20.0, end as f32);
    assert_eq!(pixel(3.0, end as f32), line, "the title ends at its line");
    // The outline goes past the line without a darker spot.
    assert_eq!(pixel(0.0, end as f32), pixel(0.0, end as f32 + 4.0));
}
